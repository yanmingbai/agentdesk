# agentdesk

[简体中文](README.md) | **English**

A desktop-interaction layer for AI agents: agents can *see* the screen, *click* real widgets, and *type* into inputs — reliably.
Developed and verified on **Pop!_OS 26.04 (COSMIC, Wayland)**; works on other Wayland/XWayland desktops.

Shipped as **MCP server + CLI + agent skill docs**. Any MCP-capable agent (Qoder, Claude Code, Cline, …) can use it; environments without MCP use the CLI.

## Why

GUI automation for agents is painful today:

- Screen content is only available as full screenshots fed to vision models — expensive and imprecise;
- Wayland has no `xdotool`; keyboard injection means hand-crafting ydotool keycodes, and IMEs mangle CJK input;
- Mouse injection is essentially broken on COSMIC/libcosmic; coordinate clicks are unreliable.

agentdesk's approach: **use the accessibility (AT-SPI) UI tree as the primary path** — locate widgets by text and invoke their actions directly, no screenshots, no coordinates. Screenshots and raw input injection are fallbacks only. The same capabilities are exposed as MCP tools and as a CLI.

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

The prompt has a **settings button** in its top-left corner: switch the timeout default action (accept/reject), adjust the wait time in 5-second steps, and pick the UI language (中文 / English). Changes are saved immediately and re-arm the running countdown, no manual config editing needed.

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
./install/install.sh          # build both binaries into ~/.local/bin + install skill docs
agentdesk doctor --fix        # self-check, enables the AT-SPI bridge
```

Register as an MCP server (Qoder settings / Claude Code):

```bash
claude mcp add agentdesk -- /home/<you>/.local/bin/agentdesk-mcp
```

```json
{ "mcpServers": { "agentdesk": { "command": "/home/<you>/.local/bin/agentdesk-mcp", "args": [] } } }
```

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

## Known limitations

- COSMIC-native (libcosmic) apps have incomplete AT-SPI coverage; browsers / Electron / GTK / Qt apps are well covered. Fall back to screenshots and Tab-key traversal.
- Wayland has no absolute cursor positioning: `mouse` is best effort; prefer `ui_click`.
- Multi-monitor screenshots are coordinate-stitched; use `target:"window:<title substring>"` for window shots. Scaled displays may skew bboxes.
- Snapshot element ids expire after 10 minutes.

## Development

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
```

Layout: `crates/agentdesk-core` (capabilities) · `crates/agentdesk-mcp` (stdio MCP server) · `crates/agentdesk-cli` (CLI) · `skill/` · `install/` · `docs/`.

## License

MIT
