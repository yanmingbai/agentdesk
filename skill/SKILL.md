---
name: agentdesk
description: 桌面交互层（截图、无障碍 UI 树、键鼠注入、剪贴板、等待）。当任务需要查看屏幕内容、找到并点击界面按钮/菜单、向输入框写文字、切换或等待窗口、做 GUI 自动化验证时，优先使用 agentdesk 的 MCP 工具（doctor/screenshot/windows/ui_snapshot/ui_click/ui_set_text/ui_focus/key/type_text/clipboard/wait_for）或同名 CLI，而不是截图后猜坐标、也不要手拼 ydotool/xdotool 命令。
---

# agentdesk 使用指南

面向 AI 智能体的桌面交互层，基于 Pop!_OS（COSMIC Wayland）开发验证。
效率核心：**无障碍 UI 树按文本定位控件**（免截图、免坐标、省 token）；截图与坐标点击仅作兜底。

## 黄金路径（每次 GUI 操作先想这条路）

1. `doctor` —— 新环境/报错时先自检（`fix=true` 自动启用无障碍桥）
2. `windows` —— 列出应用与窗口，确定目标 app / 窗口标题
3. `ui_snapshot` —— 拿结构化控件：`app:"chrome"` 或 `window:"设置"`，配合 `query:"保存"` 直接检索文本；返回 `id`（形如 `s1712345678-1234:0/2/1`）
4. `ui_click` / `ui_set_text` / `ui_focus` —— 用元素 id 执行动作，不依赖鼠标坐标
5. `wait_for` —— 等文本/窗口出现（替代 sleep 盲等），再继续下一步
6. 仅在 UI 树不可用时：`screenshot`（`target:"window:标题子串"` 截指定窗口）看画面；坐标点击（`mouse`）在 COSMIC 上常无效，不要首选

## 键鼠与文本

- `key`：组合键。单个 `"ctrl+v"` 或序列 `["ctrl+l","enter"]`；`gap_ms` 控制步骤间隔（展开弹层/下拉框后建议 ≥800ms）
- `type_text`：`mode:"auto"` 短 ASCII 走按键、中文/长文本走"剪贴板+粘贴"并自动还原剪贴板；终端窗口粘贴用 `paste_key:"ctrl+shift+v"`
- `ui_set_text` 优先用无障碍 EditableText 直接设值，失败自动回退粘贴
- `clipboard`：`get` / `set`

> **输入权限门**：`key` / `type_text` / `mouse` 执行前会弹窗请用户确认（接受 / 拒绝 / 等待），等待期间调用会阻塞到用户决定或超时（默认 15s 后按默认动作）。被拒绝说明用户不想被打扰：**不要立即重试或换工具绕开**，改为向用户说明需求或等用户明确同意后再试。`ui_click` / `ui_set_text` 等无障碍动作不弹窗。

## 已知限制（判断用哪条路）

- COSMIC 原生应用（libcosmic）AT-SPI 覆盖不完整；浏览器（Chrome/Electron）、GTK、Qt 应用覆盖好
- 多显示器是按坐标拼接：整屏截图 = 各屏横向拼接；窗口截图用 `target:"window:子串"`
- 双屏下 a11y bbox 与截图坐标在 100% 缩放下一致；有缩放误差时用截图裁剪兜底
- 快照 element id 10 分钟内有效，过期重新 `ui_snapshot`
- `mouse` 注入是尽力而为（Wayland 无绝对定位），点击语义优先 `ui_click`

## 故障排查

| 症状 | 处理 |
|---|---|
| `ui_snapshot` 应用数为 0 | 跑 `doctor fix=true`；重启目标应用再试 |
| `ydotool` 报错 | `systemctl --user start ydotoold`（或运行 install/install.sh） |
| 截图失败 | `doctor` 看 cosmic-screenshot 一项；确认在图形会话内（有 WAYLAND_DISPLAY） |
| 键盘输入被输入法拦截 | 已内置：按键路径自动临时切 fcitx5 英文键盘；中文统一走粘贴 |

## CLI 等价用法（无 MCP 的智能体）

```bash
agentdesk doctor --fix
agentdesk windows
agentdesk snapshot --app chrome --query 保存
agentdesk click 's1712345678-1234:0/2/1'
agentdesk set-text 's1712345678-1234:0/2/1' --text '你好'
agentdesk key "ctrl+v"
agentdesk wait --text 完成 --timeout-ms 20000
```

CLI 输出统一为 JSON，可直接解析。
