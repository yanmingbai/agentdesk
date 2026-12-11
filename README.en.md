# agentdesk

**[简体中文](README.md) | English**

[![CI](https://github.com/yanmingbai/agentdesk/actions/workflows/ci.yml/badge.svg)](https://github.com/yanmingbai/agentdesk/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yanmingbai/agentdesk)](https://github.com/yanmingbai/agentdesk/releases)
![License](https://img.shields.io/badge/license-MIT-green)
![Platform](https://img.shields.io/badge/platform-Pop!__OS%20%2F%20COSMIC%20%2F%20Wayland-5c6ac4)

A **desktop-interaction layer** for AI agents: agents can *see* the screen, *click* real widgets, and *type* into inputs — and they must **ask you before touching your keyboard or mouse**.

Developed and verified on **Pop!_OS 26.04 (COSMIC, Wayland)**; works on other Wayland/XWayland desktops.

<p align="center"><img src="docs/images/hero-en.png" alt="agentdesk permission prompt and settings panel" width="960"></p>

Shipped as **MCP server + CLI + agent skill docs**. Any MCP-capable agent (Qoder, Claude Code, Cline, …) can use it; environments without MCP use the CLI.

## Highlights

- **Accessibility first**: locate widgets by text in the AT-SPI tree and invoke their actions directly — no screenshots, no coordinates, no pixel gambling.
- **Input permission gate**: a top-anchored prompt (Accept / Reject / Wait) appears before any keyboard/mouse injection; on timeout the configured default applies. Agents can't act while you work.
- **Wait without interruption**: Wait collapses the prompt into a draggable floating pill with the countdown still running; a gear panel changes the default action, wait time and UI language on the fly.
- **Bilingual UI**: the prompt and settings panel speak Chinese / English, switchable from a dropdown.
- **One integration, many agents**: the same capabilities ship as MCP tools, CLI commands and an agent skill.
- **One-command self-check**: `agentdesk doctor --fix` verifies screenshots / injection / accessibility / clipboard / monitors and fixes common issues.

## Why

GUI automation for agents is painful today:

- Screen content is only available as full screenshots fed to vision models — expensive and imprecise;
- Wayland has no `xdotool`; keyboard injection means hand-crafting ydotool keycodes, and IMEs mangle CJK input;
- Mouse injection is essentially broken on COSMIC/libcosmic; coordinate clicks are unreliable.

agentdesk's approach: **use the accessibility (AT-SPI) UI tree as the primary path** — locate widgets by text and invoke their actions directly, no screenshots, no coordinates. Screenshots and raw input injection are fallbacks only, and all injection passes through the permission gate first.

## Tools (12)

| Tool | Purpose |
|---|---|
| `doctor` | Environment self-check (screenshot / ydotoold / AT-SPI / clipboard / monitors); `fix` enables accessibility |
| `screenshot` | Full screen / one monitor / a window, with crop and JPEG compression |
| `windows` | List apps and top-level windows (title, bbox, focus) |
| `ui_snapshot` | Accessibility tree: text, role, bbox, actions; filter by text |
| `ui_click` | Invoke an element's accessibility action (click/press/activate…) |
| `ui_set_text` | Write text into an input (EditableText first, paste fallback) |
| `ui_focus` | Move focus to an element |
| `key` | Key combos via kernel-level uinput (reliable on Wayland) |
| `type_text` | Text input: short ASCII via keys, CJK via clipboard-paste with restore |
| `mouse` | Mouse move/click (best effort; warns that coordinate clicks are unreliable) |
| `clipboard` | Read/write clipboard |
| `wait_for` | Poll until text or a window appears |

### Input permission gate

`key`, `type_text` and `mouse` ask the user before executing: a top-anchored, always-on-top prompt (wlr-layer-shell, does not steal keyboard focus) offers **Accept / Reject / Wait**. Wait collapses it into a draggable floating pill while the countdown continues; on timeout the configured default (reject by default) applies. This keeps agents from touching your keyboard/mouse while you work.

The **gear** in the top-left corner expands a settings panel: switch the timeout default action (accept/reject), adjust the wait time in 5-second steps, and pick the UI language (中文 / English). Changes are saved immediately and re-arm the running countdown, no manual config editing needed.

```toml
# ~/.config/agentdesk/config.toml
[gate]
enabled = true
timeout_secs = 15
default_action = "reject"   # or "accept"

[ui]
language = "zh"             # or "en"; AGENTDESK_LANG overrides temporarily
```

`agentdesk config get` / `agentdesk config set gate.timeout_secs 30` / `agentdesk config set ui.language en`; disable temporarily with `AGENTDESK_GATE=0`. On first install the installer asks for the UI language (non-interactive installs default to Chinese).

No pending prompt? Run `agentdesk config ui`, or open "agentdesk 设置" from the app menu — same graphical settings panel.

## Install

Requirements (usually present on Pop!_OS): `cosmic-screenshot`, `ydotool`, `wl-clipboard`, Rust toolchain. Building the gate also needs GTK3 and layer-shell dev packages: `sudo apt install libgtk-3-dev libgtk-layer-shell-dev` (without `libgtk-layer-shell0` at runtime the prompt degrades to a plain window).

```bash
# One-shot: build release binaries (agentdesk / agentdesk-mcp / agentdesk-gate)
# into ~/.local/bin, install skill docs, app-menu entry and the ydotoold user service
./install/install.sh

# Or manually
cargo install --path crates/agentdesk-cli
cargo install --path crates/agentdesk-mcp

# Self-check (also enables the AT-SPI bridge)
agentdesk doctor --fix
```

### Register as an MCP server

Qoder (Settings → MCP servers, or edit the config):

```json
{
  "mcpServers": {
    "agentdesk": {
      "command": "/home/<you>/.local/bin/agentdesk-mcp",
      "args": []
    }
  }
}
```

Claude Code:

```bash
claude mcp add agentdesk -- /home/<you>/.local/bin/agentdesk-mcp
```

### Agent skill

`install.sh` copies `skill/` into `~/.qoder-cn/skills/agentdesk/` and `~/.claude/skills/agentdesk/` (when present). Agents with the skill prefer it for "look at the screen / click a button / type text" tasks.

## Golden path

```
windows → ui_snapshot(app:"chrome", query:"Login") → ui_click(element_id)
        → ui_set_text(element_id, "...") → wait_for(text:"Welcome")
```

CLI equivalent:

```bash
agentdesk windows
agentdesk snapshot --app chrome --query Login
agentdesk click 's1712345678-1234:0/2/1'
agentdesk set-text 's1712345678-1234:0/2/1' --text hello
agentdesk wait --text Welcome
```

## Architecture

```mermaid
flowchart LR
    A[AI agent<br/>Qoder · Claude Code · Cline] -->|MCP stdio| B[agentdesk-mcp]
    A -->|shell| C[agentdesk CLI]
    B --> D[agentdesk-core]
    C --> D[agentdesk-core]
    D --> E[AT-SPI tree<br/>snapshot / click / set-text]
    D --> F[cosmic-screenshot<br/>capture and stitching]
    D --> G[ydotool · wl-clipboard<br/>keys, mouse, clipboard]
    D -.ask before injecting.-> H[agentdesk-gate<br/>permission prompt]
```

- `agentdesk-core`: capability layer — AT-SPI client, screenshot stitching, input injection and snapshot storage in one place.
- `agentdesk-mcp`: stdio MCP server with a minimal JSON-RPC implementation; stdout carries protocol frames only.
- `agentdesk-cli`: one command per tool, plus `doctor`, `config` and other operator commands.
- `agentdesk-gate`: the permission prompt (GTK3 + wlr-layer-shell) as a separate process; exit codes 0 accept / 2 reject / anything else treated as reject (fail-closed).

## Compatibility & known limitations

- COSMIC-native (libcosmic) apps have incomplete AT-SPI coverage; browsers / Electron / GTK / Qt apps are well covered. Fall back to screenshots and Tab-key traversal.
- Wayland has no absolute cursor positioning: `mouse` is best effort; prefer `ui_click`.
- Multi-monitor screenshots are coordinate-stitched; use `target:"window:<title substring>"` for window shots. Scaled displays may skew bboxes.
- Snapshot element ids expire after 10 minutes.
- Dragging the permission pill is manual-only (synthetic input cannot press-drag-release).

## Development

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
```

Layout: `crates/agentdesk-core` (capabilities) · `crates/agentdesk-mcp` (stdio MCP server) · `crates/agentdesk-cli` (CLI) · `crates/agentdesk-gate` (permission prompt) · `skill/` · `install/` · `docs/`.

More: [Architecture](docs/architecture.md) · [Tools](docs/tools.md) · [Troubleshooting](docs/troubleshooting.md) · [Development](docs/development.md)

## Uninstall

```bash
./install/install.sh --uninstall
# or manually: remove ~/.local/bin/{agentdesk,agentdesk-mcp,agentdesk-gate}, skill dirs, ~/.cache/agentdesk
```

## License

[MIT](LICENSE)
