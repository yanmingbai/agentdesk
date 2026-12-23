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
- **Input permission gate**: a top-anchored prompt (Accept / Reject / Wait / Reject & Stop) appears before any keyboard/mouse injection; on timeout the configured default applies. Agents can't act while you work.
- **Observation binding**: `ui_click` / `ui_focus` / `ui_set_text` re-check the target widget's live name and role before acting; if the UI changed, they refuse and ask for a fresh snapshot instead of clicking the wrong thing.
- **See what happens**: `highlight` draws an orange box + text label over the widget about to be acted on (click-through, auto-dismiss); `dry_run` previews parameters and the target window without injecting anything.
- **Emergency stop**: `agentdesk gate stop` (or MCP `session_stop`, or "Reject & Stop" in the prompt) freezes all injection and UI actions until `gate resume` / `session_resume`.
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

## Tools (16)

| Tool | Purpose |
|---|---|
| `doctor` | Environment self-check (screenshot / ydotoold / AT-SPI / clipboard / monitors); `fix` enables accessibility |
| `screenshot` | Full screen / one monitor / a window, with crop and JPEG compression; hides `highlight` overlays while capturing |
| `windows` | List apps and top-level windows (title, bbox, focus) |
| `ui_snapshot` | Accessibility tree: text, role, bbox, actions; filter by text |
| `ui_click` | Invoke an element's accessibility action (click/press/activate…); observation-checked first |
| `ui_set_text` | Write text into an input (EditableText first, paste fallback); observation-checked first |
| `ui_focus` | Move focus to an element; observation-checked first |
| `key` | Key combos via kernel-level uinput (reliable on Wayland); supports `dry_run` preview |
| `type_text` | Text input: short ASCII via keys, CJK via clipboard-paste with restore; supports `dry_run` |
| `ime` | Input-method status and CJK/English switching (fcitx5 DBus: `status`/`en`/`zh`/`toggle`/`set`); no key injection, no permission gate |
| `mouse` | Mouse move/click (best effort; warns that coordinate clicks are unreliable); supports `dry_run` |
| `clipboard` | Read/write clipboard |
| `wait_for` | Poll until text or a window appears |
| `highlight` | On-screen highlight: orange rounded box + text label, positioned by `bbox` or `element_id`, auto-dismiss |
| `session_stop` | Emergency stop: freeze all input injection and UI actions until `session_resume` |
| `session_resume` | Lift the emergency stop |

Observation binding: `ui_click` / `ui_focus` / `ui_set_text` first read the target's live name and role; if they differ from the snapshot (or the node is gone) the call is refused with a hint to re-run `ui_snapshot`. Pass `force: true` when the element's name is inherently dynamic.

### Input permission gate

`key`, `type_text` and `mouse` ask the user before executing: a top-anchored, always-on-top prompt (wlr-layer-shell, does not steal keyboard focus) offers **Accept / Reject / Wait / Reject & Stop**. Wait collapses it into a draggable floating pill while the countdown continues; on timeout the configured default (reject by default) applies. **Remember after accept**: one click on Accept suppresses further prompts for the next 5 minutes by default (timeout auto-accept does not count); the prompt footer shows a hint and the setting can be turned off or adjusted. This keeps agents from touching your keyboard/mouse while you work.

**Emergency stop**: `agentdesk gate stop` (or MCP `session_stop`) writes a stop flag; all input injection, accessibility UI actions and pending/running prompts are then rejected until `agentdesk gate resume` (or `session_resume`). The prompt's "Reject & Stop" button rejects the current request and sets the stop flag; a prompt whose countdown sees an external stop closes as rejected automatically.

**Highlight**: `highlight` draws an orange box and text label over a target (`bbox` in logical coordinates or `element_id`, optional `text` and `duration_ms`, default 2.5s auto-dismiss) on a full-screen transparent overlay — click-through, no keyboard focus grab, no permission gate. `screenshot` hides it while capturing and restores it afterwards.

**Preview**: `key` / `type_text` / `mouse` accept `dry_run: true` (CLI `--dry-run`) to validate parameters and return the execution plan (key sequences, input mode and char count, mouse action, target window, stop state) without injecting, prompting or touching the clipboard.

The **gear** in the top-left corner expands a settings panel: switch the timeout default action (accept/reject), adjust the wait time in 5-second steps, toggle "Skip prompts after accept" and its duration (on by default, 5 minutes, 1-minute steps, 1–60 min), and pick the UI language (中文 / English). Changes are saved immediately and re-arm the running countdown, no manual config editing needed.

```toml
# ~/.config/agentdesk/config.toml
[gate]
enabled = true
timeout_secs = 15
default_action = "reject"   # or "accept"
trust_enabled = true        # skip prompts for a while after Accept
trust_secs = 300            # skip window in seconds, default 5 min

[ui]
language = "zh"             # or "en"; AGENTDESK_LANG overrides temporarily
```

`agentdesk config get` / `agentdesk config set gate.timeout_secs 30` / `agentdesk config set gate.trust_secs 600` / `agentdesk config set ui.language en`; disable temporarily with `AGENTDESK_GATE=0`. On first install the installer asks for the UI language (non-interactive installs default to Chinese).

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
agentdesk highlight --element-id 's1712345678-1234:0/2/1' --text "click here next"
agentdesk gate stop      # emergency stop; agentdesk gate resume to lift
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
    D -.screen highlight.-> H
```

- `agentdesk-core`: capability layer — AT-SPI client, screenshot stitching, input injection and snapshot storage in one place.
- `agentdesk-mcp`: stdio MCP server with a minimal JSON-RPC implementation; stdout carries protocol frames only.
- `agentdesk-cli`: one command per tool, plus `doctor`, `config` and other operator commands.
- `agentdesk-gate`: permission prompt + highlight overlay (GTK3 + wlr-layer-shell) as a separate process; exit codes 0 accept / 2 reject / anything else treated as reject (fail-closed).

## Compatibility & known limitations

- COSMIC-native (libcosmic) apps have incomplete AT-SPI coverage; browsers / Electron / GTK / Qt apps are well covered. Fall back to screenshots and Tab-key traversal.
- Wayland has no absolute cursor positioning: `mouse` is best effort; prefer `ui_click`.
- Multi-monitor screenshots are coordinate-stitched; use `target:"window:<title substring>"` for window shots. Scaled displays may skew bboxes.
- Snapshot element ids expire after 10 minutes.
- Dragging the permission pill is manual-only (synthetic input cannot press-drag-release).
- `highlight` takes logical screen coordinates (same as `ui_snapshot` / `windows` bboxes), scaled to physical pixels per monitor, and draws on the monitor containing the box. Click-through relies on compositor support for input shapes; implemented via the protocol on COSMIC, not verified by automated click-through tests.
- The emergency stop flag lives at `~/.cache/agentdesk/input-stopped` (override with `AGENTDESK_STOP_FLAG`); if a stale flag blocks everything, run `agentdesk gate resume`.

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
