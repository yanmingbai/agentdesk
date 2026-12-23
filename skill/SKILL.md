---
name: agentdesk
description: 桌面交互层（截图、无障碍 UI 树、屏幕高亮标注、键鼠注入、输入法切换、剪贴板、等待）。当任务需要查看屏幕内容、找到并点击界面按钮/菜单、向输入框写文字、切换中英文输入法、向用户指出界面上某处、切换或等待窗口、做 GUI 自动化验证时，优先使用 agentdesk 的 MCP 工具（doctor/screenshot/windows/ui_snapshot/ui_click/ui_set_text/ui_focus/key/type_text/ime/clipboard/wait_for/highlight/session_stop/session_resume）或同名 CLI，而不是截图后猜坐标、也不要手拼 ydotool/xdotool 命令。
---

# agentdesk 使用指南

面向 AI 智能体的桌面交互层，基于 Pop!_OS（COSMIC Wayland）开发验证。
效率核心：**无障碍 UI 树按文本定位控件**（免截图、免坐标、省 token）；截图与坐标点击仅作兜底。

## 黄金路径（每次 GUI 操作先想这条路）

1. `doctor` —— 新环境/报错时先自检（`fix=true` 自动启用无障碍桥）
2. `windows` —— 列出应用与窗口，确定目标 app / 窗口标题
3. `ui_snapshot` —— 拿结构化控件：`app:"chrome"` 或 `window:"设置"`，配合 `query:"保存"` 直接检索文本；返回 `id`（形如 `s1712345678-1234:0/2/1`）
4. `ui_click` / `ui_set_text` / `ui_focus` —— 用元素 id 执行动作，不依赖鼠标坐标；执行前自动做**观测绑定校验**（比对目标当前名称/角色与快照），不一致说明界面变了，重新 `ui_snapshot` 拿新 id 再试
5. `wait_for` —— 等文本/窗口出现（替代 sleep 盲等），再继续下一步
6. 仅在 UI 树不可用时：`screenshot`（`target:"window:标题子串"` 截指定窗口）看画面；坐标点击（`mouse`）在 COSMIC 上常无效，不要首选
7. 需要向用户指出"要操作这里"时：`highlight`（给 `element_id` 或 `bbox`，可带 `text`；浮层自动消失，截图时自动隐藏）

## 键鼠与文本

- `key`：组合键。单个 `"ctrl+v"` 或序列 `["ctrl+l","enter"]`；`gap_ms` 控制步骤间隔（展开弹层/下拉框后建议 ≥800ms）
- `type_text`：`mode:"auto"` 短 ASCII 走按键、中文/长文本走"剪贴板+粘贴"并自动还原剪贴板；终端窗口粘贴用 `paste_key:"ctrl+shift+v"`
- `ime`：输入法状态与中英文切换（走 fcitx5 DBus，不弹权限门）：`status` 查询、`en` 切英文键盘布局、`zh` 切中文输入法、`toggle` 等同 Ctrl+Space（多输入法组里不保证是英文）、`set` 按名字切。**不要用 `key "ctrl+space"` 切输入法**（实测不生效）
- `ui_set_text` 优先用无障碍 EditableText 直接设值，失败自动回退粘贴
- `clipboard`：`get` / `set`
- **预演**：`key` / `type_text` / `mouse` 传 `dry_run:true`（CLI `--dry-run`）只校验参数并返回执行计划（按键序列、输入模式与字符数、鼠标动作、目标窗口、是否急停），不注入、不弹窗、不改剪贴板

> **输入权限门**：`key` / `type_text` / `mouse` 执行前会弹窗请用户确认（接受 / 拒绝 / 等待 / 拒绝并停止），等待期间调用会阻塞到用户决定或超时（默认 15s 后按默认动作）。用户点一次「接受」后默认接下来 5 分钟内不再弹窗（设置里可开关/调时长，`dry_run` 不弹窗）；被拒绝说明用户不想被打扰：**不要立即重试或换工具绕开**，改为向用户说明需求或等用户明确同意后再试。`ui_click` / `ui_set_text` 等无障碍动作不弹窗。

> **全局急停**：用户说停下、你自己发现操作偏离目标、或连点几次都失败时，调用 `session_stop`（CLI：`agentdesk gate stop`）立即冻结所有输入注入、无障碍 UI 动作与权限门请求；急停期间这些调用会直接报错。只有用户明确同意继续后才调用 `session_resume`（`agentdesk gate resume`）。`dry_run` 结果里的 `input_stopped` 可用来判断当前是否处于急停。

> **高亮标注**：`highlight` 不需要权限门，也不属于注入；用 `element_id`（实时坐标 + 观测绑定校验，标签缺省为元素名）或 `bbox`（逻辑坐标，与 `ui_snapshot`/`windows` 一致）定位，`duration_ms` 默认 2500（500–60000）。适合"先框给用户看，再征得同意后操作"。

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
| 观测绑定校验失败 | 界面已变化：重新 `ui_snapshot` 拿新 id；元素名本身动态变化才用 `force:true` |
| 报"全局急停生效中" | 用户或你开启了急停：不要绕过，先向用户确认，再 `session_resume` / `agentdesk gate resume` |
| `highlight` 没看到标注 | `doctor` 看截图与图形会话；确认坐标是逻辑屏幕坐标（与 snapshot bbox 一致）；默认 2.5s 后消失，可调大 `duration_ms` |
| `ydotool` 报错 | `systemctl --user start ydotoold`（或运行 install/install.sh） |
| 截图失败 | `doctor` 看 cosmic-screenshot 一项；确认在图形会话内（有 WAYLAND_DISPLAY） |
| 键盘输入被输入法拦截 | 已内置：按键路径按 fcitx5 状态自动临时切到键盘布局并还原原输入法；中文统一走粘贴；要主动切中英文用 `ime`（`en`/`zh`），不要注入 Ctrl+Space |

## CLI 等价用法（无 MCP 的智能体）

```bash
agentdesk doctor --fix
agentdesk windows
agentdesk snapshot --app chrome --query 保存
agentdesk click 's1712345678-1234:0/2/1'
agentdesk set-text 's1712345678-1234:0/2/1' --text '你好'
agentdesk key "ctrl+v" --dry-run
agentdesk ime en            # 切英文键盘布局；agentdesk ime / ime zh / ime toggle / ime set --name pinyin
agentdesk highlight --element-id 's1712345678-1234:0/2/1' --text "点这里"
agentdesk gate stop && agentdesk gate resume   # 全局急停 / 恢复
agentdesk wait --text 完成 --timeout-ms 20000
```

CLI 输出统一为 JSON，可直接解析。
