# agentdesk

**简体中文 | [English](README.en.md)**

[![CI](https://github.com/yanmingbai/agentdesk/actions/workflows/ci.yml/badge.svg)](https://github.com/yanmingbai/agentdesk/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yanmingbai/agentdesk)](https://github.com/yanmingbai/agentdesk/releases)
![License](https://img.shields.io/badge/license-MIT-green)
![Platform](https://img.shields.io/badge/platform-Pop!__OS%20%2F%20COSMIC%20%2F%20Wayland-5c6ac4)

面向 AI 智能体的**桌面交互层**：让智能体"看得见、点得着、打得进"，并且**每次动你的键鼠之前先问你**。

基于 **Pop!_OS 26.04（COSMIC 桌面，Wayland）** 开发与验证，兼容其他 Wayland / XWayland 桌面。

<p align="center"><img src="docs/images/hero-zh.png" alt="agentdesk 权限弹窗与设置面板" width="880"></p>

形态：**MCP 服务器 + CLI + Agent 技能文档**。任何支持 MCP 的智能体（Qoder、Claude Code、Cline 等）都能接入；没有 MCP 的环境用同名 CLI。

## 亮点

- **无障碍优先**：用 AT-SPI 无障碍树按文本定位控件并直接触发动作，不截屏、不猜坐标、不赌像素。
- **输入权限门**：键鼠注入前弹出置顶确认窗（可接受 / 拒绝 / 等待 / 拒绝并停止），超时按默认动作执行——智能体不能在你工作时擅自动手。
- **观测绑定校验**：`ui_click` / `ui_focus` / `ui_set_text` 执行前核对目标控件当前的名称与角色，界面变了就拒绝并提示重新快照，不会点到错位的按钮。
- **看得见的操作**：`highlight` 把即将操作的控件用橙色框 + 文字标签标在屏幕上（鼠标穿透、自动消失），`dry_run` 可以先预演参数与目标窗口而不注入。
- **全局急停**：`agentdesk gate stop`（或 MCP `session_stop`，或权限窗「拒绝并停止」）一键冻结所有注入与 UI 动作，直到 `gate resume` / `session_resume`。
- **等待不打断**：选择"等待"收起为可拖动的悬浮小窗继续倒计时；齿轮面板随时改默认动作、等待时长、界面语言。
- **双语界面**：权限窗与设置面板支持中文 / English，下拉框即时切换。
- **一次接入，多端通用**：同一套能力同时提供 MCP 工具、CLI 命令与智能体技能文档。
- **一条命令自检**：`agentdesk doctor --fix` 检查截图 / 注入 / 无障碍 / 剪贴板 / 显示器并自动修复常见问题。

## 为什么

智能体做 GUI 任务时现状很痛苦：

- 获取屏幕内容只能整屏截图喂视觉模型，token 贵且精度差；
- Wayland 没有 `xdotool`，键盘注入要自己拼 ydotool 键码，中文还会被输入法搅乱；
- 鼠标注入在 COSMIC/libcosmic 上基本不可用，坐标点击不可靠。

agentdesk 的做法：**以无障碍（AT-SPI）UI 树为主路径**——用文本定位按钮/输入框并直接触发动作，不截屏、不猜坐标；截图、键鼠注入只作兜底。键鼠注入被权限门统一拦截，误操作与打扰都被关在门外。

## 能力（16 个工具）

| 工具 | 作用 |
|---|---|
| `doctor` | 环境自检（截图 / ydotoold / AT-SPI / 剪贴板 / 显示器），`fix` 自动启用无障碍 |
| `screenshot` | 整屏 / 单显示器 / 指定窗口截图，区域裁剪、JPEG 压缩；截图时自动隐藏 highlight 标注 |
| `windows` | 列出应用与顶层窗口（标题、坐标、聚焦状态） |
| `ui_snapshot` | 读取无障碍 UI 树：文本、角色、bbox、可执行动作，支持按文本过滤 |
| `ui_click` | 对元素执行无障碍动作（click/press/activate…）；执行前做观测绑定校验 |
| `ui_set_text` | 向输入控件写文本（EditableText 优先，失败回退粘贴）；执行前做观测绑定校验 |
| `ui_focus` | 焦点移到元素；执行前做观测绑定校验 |
| `key` | 组合键注入（内核级 uinput，Wayland 可靠）；支持 `dry_run` 预演 |
| `type_text` | 文本输入：短 ASCII 按键 / 中文走剪贴板粘贴并自动还原；支持 `dry_run` |
| `ime` | 输入法状态与中英文切换（fcitx5 DBus：`status`/`en`/`zh`/`toggle`/`set`），不注入键盘、不弹权限门 |
| `mouse` | 鼠标移动/点击（尽力而为，坐标点击不可靠时给出提示）；支持 `dry_run` |
| `clipboard` | 剪贴板读写 |
| `wait_for` | 轮询等待文本或窗口出现 |
| `highlight` | 屏幕高亮标注：橙色圆角框 + 文字标签，按 `bbox` 或 `element_id` 定位，到时自动消失 |
| `session_stop` | 全局急停：冻结所有输入注入与 UI 动作，直到 `session_resume` |
| `session_resume` | 解除全局急停 |

观测绑定校验：`ui_click` / `ui_focus` / `ui_set_text` 会先读取目标节点当前的名称与角色，与快照记录不一致（或节点已关闭）时拒绝执行并提示重新 `ui_snapshot`；元素名称本身动态变化时可传 `force: true` 跳过。

### 输入权限门

`key` / `type_text` / `mouse` 在执行前会弹出确认窗（顶部置顶、不抢键盘焦点），可选**接受 / 拒绝 / 等待 / 拒绝并停止**；等待会收起为可拖动的悬浮小窗，倒计时继续，超时按默认动作（默认拒绝）执行。**同意后免询问**：点一次「接受」后，默认接下来 5 分钟内不再弹窗（超时自动同意不算），弹窗底部会提示；可在设置面板或配置里关闭、调整时长。避免智能体在你工作时擅自操作键鼠。

**全局急停**：`agentdesk gate stop`（或 MCP `session_stop`）写入停止标志后，所有输入注入、无障碍 UI 动作与键鼠权限门（含正在排队/倒计时的弹窗）一律按拒绝处理，直到 `agentdesk gate resume`（或 `session_resume`）。权限窗里的「拒绝并停止」按钮会拒绝当前请求并同时置急停；弹窗倒计时期间检测到外部急停也会自动按拒绝退出。

**高亮标注**：`highlight` 用全屏透明覆盖层在目标位置画橙色框与文字标签（`bbox` 逻辑坐标或 `element_id`，可带 `text` 与 `duration_ms`，默认 2.5 秒自动消失），鼠标穿透、不抢键盘焦点，用于向用户说明"我要点这里"；不需要权限门，`screenshot` 时自动隐藏、截完恢复。

**预演**：`key` / `type_text` / `mouse` 传 `dry_run: true`（CLI `--dry-run`）只做参数校验并返回执行计划（按键序列、输入模式与字符数、鼠标动作、目标窗口、是否急停），不注入、不弹窗、不改剪贴板。

点左上角**齿轮**展开设置面板：切换超时默认动作（同意/拒绝）、加减等待时间（5 秒步进）、开关「同意后免询问」与调节免询问时长（默认开启、5 分钟，1 分钟步进，1–60 分钟）、切换界面语言（中文 / English），改动即时保存并对当前倒计时生效，无需手改配置文件。

```toml
# ~/.config/agentdesk/config.toml
[gate]
enabled = true
timeout_secs = 15
default_action = "reject"   # 或 accept
trust_enabled = true        # 同意后一段时间内不再询问
trust_secs = 300            # 免询问时长（秒），默认 5 分钟

[ui]
language = "zh"             # 或 en；AGENTDESK_LANG 可临时覆盖
```

`agentdesk config get` / `agentdesk config set gate.timeout_secs 30` / `agentdesk config set gate.trust_secs 600` / `agentdesk config set ui.language en`；临时关闭：`AGENTDESK_GATE=0`。安装器首次安装时会询问界面语言（非交互安装默认中文）。

没有请求弹窗时也可以调参数：运行 `agentdesk config ui`，或从应用菜单打开「agentdesk 设置」，用的是同一套图形设置面板。

## 安装

依赖（Pop!_OS 通常已具备）：`cosmic-screenshot`（截图）、`ydotool`（键鼠注入）、`wl-clipboard`（剪贴板）、Rust 工具链（构建）。构建权限门还需要 GTK3 与 layer-shell 开发包：`sudo apt install libgtk-3-dev libgtk-layer-shell-dev`（运行时缺 `libgtk-layer-shell0` 时确认窗自动降级为普通窗口）。

```bash
# 一键安装：构建 release 二进制（agentdesk / agentdesk-mcp / agentdesk-gate）
# → ~/.local/bin，安装技能文档、应用菜单入口与 ydotoold 用户服务
./install/install.sh

# 或手动
cargo install --path crates/agentdesk-cli
cargo install --path crates/agentdesk-mcp

# 自检（顺带启用 AT-SPI 无障碍桥）
agentdesk doctor --fix
```

### 注册到 MCP 客户端

Qoder（设置 → MCP 服务器，或编辑配置）：

```json
{
  "mcpServers": {
    "agentdesk": {
      "command": "/home/<你>/.local/bin/agentdesk-mcp",
      "args": []
    }
  }
}
```

Claude Code：

```bash
claude mcp add agentdesk -- /home/<你>/.local/bin/agentdesk-mcp
```

### 智能体技能

`install.sh` 会把 `skill/` 复制到 `~/.qoder-cn/skills/agentdesk/` 与 `~/.claude/skills/agentdesk/`（存在才装）。装有技能的智能体在"看屏幕 / 点按钮 / 输文字"类任务里会优先选它。

## 典型工作流

```
windows → 找到目标窗口
ui_snapshot(app:"chrome", query:"登录") → 拿到元素 id
ui_click(element_id) → 点击
ui_set_text(element_id, "你好") → 写输入框（自动处理输入法与剪贴板）
wait_for(text:"登录成功") → 等结果
```

无 MCP 时 CLI 等价：

```bash
agentdesk windows
agentdesk snapshot --app chrome --query 登录
agentdesk click 's1712345678-1234:0/2/1'
agentdesk set-text 's1712345678-1234:0/2/1' --text 你好
agentdesk wait --text 登录成功
agentdesk highlight --element-id 's1712345678-1234:0/2/1' --text "下一步点这里"
agentdesk gate stop      # 全局急停；agentdesk gate resume 恢复
```

## 架构

```mermaid
flowchart LR
    A[AI 智能体<br/>Qoder · Claude Code · Cline] -->|MCP stdio| B[agentdesk-mcp]
    A -->|shell| C[agentdesk CLI]
    B --> D[agentdesk-core]
    C --> D[agentdesk-core]
    D --> E[AT-SPI 无障碍树<br/>snapshot / click / set-text]
    D --> F[cosmic-screenshot<br/>截图与多屏拼接]
    D --> G[ydotool · wl-clipboard<br/>键鼠与剪贴板]
    D -.注入前征求同意.-> H[agentdesk-gate<br/>权限弹窗]
    D -.屏幕标注.-> H
```

- `agentdesk-core`：能力层，AT-SPI 直连、截图拼接、输入注入、快照存储全部只写一份。
- `agentdesk-mcp`：stdio MCP 服务器，自有最小 JSON-RPC 实现，stdout 只放协议报文。
- `agentdesk-cli`：与工具一一对应的命令行；`doctor`、`config` 等运维能力也在这里。
- `agentdesk-gate`：权限弹窗 + 高亮浮层（GTK3 + wlr-layer-shell），独立进程，exit code 语义：0 接受 / 2 拒绝 / 其他按拒绝处理（fail-closed）。

## 兼容性与已知限制

- COSMIC 原生应用（libcosmic）的 AT-SPI 覆盖不完整；浏览器 / Electron / GTK / Qt 应用覆盖好。UI 树不可用时截图与键盘 Tab 遍历兜底。
- Wayland 无光标绝对定位：`mouse` 注入尽力而为，语义化点击请用 `ui_click`。
- 多显示器按坐标拼接，窗口截图用 `target:"window:标题子串"`；有缩放的显示器上 bbox 可能有偏差。
- 快照（element id）10 分钟过期。
- 权限门弹窗的拖拽目前只能人工操作（自动化注入无法完成按住拖动）。
- `highlight` 用逻辑屏幕坐标（与 `ui_snapshot` / `windows` 的 bbox 一致），按显示器缩放换算为物理像素绘制，标注显示在框所在的那块显示器上；鼠标穿透依赖合成器对输入形状的支持，在 COSMIC 上按接口实现、未做自动化点击穿透实测。
- 全局急停标志文件 `~/.cache/agentdesk/input-stopped`（`AGENTDESK_STOP_FLAG` 可覆盖）；若残留导致全部操作被拒，执行 `agentdesk gate resume` 解除。

## 开发

```bash
cargo build --workspace          # 构建全部二进制
cargo test --workspace           # 单测 + MCP 握手集成测试
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
```

结构：`crates/agentdesk-core`（能力层）· `crates/agentdesk-mcp`（stdio MCP 服务器）· `crates/agentdesk-cli`（CLI）· `crates/agentdesk-gate`（权限弹窗）· `skill/`（技能文档）· `install/`（安装器）· `docs/`（文档）。

更多：[架构说明](docs/architecture.md) · [工具参考](docs/tools.md) · [操作流程与耗时画像](docs/workflow-timing.md) · [故障排查](docs/troubleshooting.md) · [开发指南](docs/development.md)

## 卸载

```bash
./install/install.sh --uninstall
# 或手动：删除 ~/.local/bin/{agentdesk,agentdesk-mcp,agentdesk-gate}、技能目录、~/.cache/agentdesk
```

## License

[MIT](LICENSE)
