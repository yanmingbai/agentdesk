# 工具参考

所有工具在 MCP（`agentdesk-mcp`）与 CLI（`agentdesk`）中能力一致；MCP 参数名即 JSON 字段，CLI 见各节。

约定：`element_id` 形如 `s1712345678-1234:0/2/1`，由 `ui_snapshot` 返回，10 分钟内有效。

---

## 输入权限门（key / type_text / mouse 前置）

所有键鼠注入（`key`、`type_text`、`mouse`）在真正执行前会弹出确认窗（`agentdesk-gate`，layer-shell 置顶、不抢键盘焦点）：

- **接受**：放行本次操作；**拒绝**：工具返回错误；**等待**：窗口收起为顶部小浮窗（可拖动），倒计时继续
- 超时未操作按配置的默认动作（同意/拒绝）执行；多个并发请求自动排队，一次只弹一个
- 窗口左上角齿轮：展开设置面板，可直接切换超时默认动作、加减等待时间（5 秒步进，5–300s），改动即时写入 config.toml 并让当前倒计时按新时长重新计时
- `ui_click` / `ui_focus` / `ui_set_text` 等无障碍动作不经过权限门

配置 `~/.config/agentdesk/config.toml`：

```toml
[gate]
enabled = true        # 临时关闭：AGENTDESK_GATE=0
timeout_secs = 15     # 超时秒数
default_action = "reject"   # 超时默认：accept 或 reject

[ui]
language = "zh"       # 界面语言：zh 或 en；AGENTDESK_LANG 可临时覆盖
```

CLI：`agentdesk config get`；`agentdesk config set gate.timeout_secs 30`（支持 gate.enabled / gate.timeout_secs / gate.default_action / ui.language）；`agentdesk config ui` 打开独立的图形设置窗（等价于请求弹窗里的齿轮面板，无需等待请求；安装器同时提供应用菜单「agentdesk 设置」入口）。界面语言在设置面板里用下拉框切换，即时生效；安装器首次安装时也会询问（非交互安装默认中文）。

## doctor

环境自检。检查项：cosmic-screenshot、截图冒烟（含黑屏检测）、ydotoold 与 /dev/uinput、wl-clipboard、显示器布局、AT-SPI（IsEnabled 与已注册应用数）。

| 参数 | 类型 | 说明 |
|---|---|---|
| `fix` | bool | true 时自动启用无障碍桥并重查 |

CLI：`agentdesk doctor --fix`

返回：`{session, ok, checks:[{name, ok, detail}]}`

## screenshot

| 参数 | 类型 | 说明 |
|---|---|---|
| `target` | string | `full`（默认）\| `monitor:<名称或序号>` \| `window:<标题子串>` |
| `bbox` | object | 在 target 基础上再裁剪 `{x,y,width,height}`（拼接图像素坐标） |
| `format` | string | `jpeg`（默认）/ `png` |
| `quality` | int | JPEG 质量，默认 82 |
| `max_width` | int | 超宽等比缩小 |

CLI：`agentdesk shot --target "window:设置" --max-width 1200 [--x --y --width --height]`

返回：文字部分 `{path,width,height,format,target,crop,full_width,full_height,monitors}`，MCP 同时附 image 内容。

## windows

无参数。列出应用与顶层窗口。

CLI：`agentdesk windows`

返回：`[{app, windows:[{title, bbox, focused}]}]`

## ui_snapshot

| 参数 | 类型 | 说明 |
|---|---|---|
| `app` | string | 应用名子串（chrome/qoder/cosmic-files…） |
| `window` | string | 窗口标题子串 |
| `query` | string | 按名称/角色/内容过滤（不区分大小写） |
| `max_nodes` | int | 默认 300 |
| `max_depth` | int | 默认 14 |
| `include_unnamed` | bool | 默认 false，包含无名节点 |

CLI：`agentdesk snapshot --app chrome --query 保存`

返回：`{snapshot_id, apps, scanned, truncated, nodes:[{id, role, name, value?, bbox?, actions?, states?, depth}]}`

## ui_click

| 参数 | 类型 | 说明 |
|---|---|---|
| `element_id` | string | 必填 |
| `action` | string | 指定动作名；缺省按 click→press→activate→toggle→open 选择 |

CLI：`agentdesk click '<element_id>' [--action press]`

## ui_focus

`element_id` 必填。CLI：`agentdesk focus '<element_id>'`

## ui_set_text

| 参数 | 类型 | 说明 |
|---|---|---|
| `element_id` | string | 必填 |
| `text` | string | 必填 |
| `paste_key` | string | 粘贴快捷键，默认 `ctrl+v`；终端用 `ctrl+shift+v` |

先试 `EditableText.SetTextContents`，失败则聚焦 + 剪贴板粘贴（自动还原原剪贴板）。

CLI：`agentdesk set-text '<element_id>' --text '你好'`

## key

| 参数 | 类型 | 说明 |
|---|---|---|
| `keys` | string \| string[] | `"ctrl+v"` 或 `["ctrl+l","enter"]` |
| `gap_ms` | int | 多步间隔，默认 800（展开弹层后建议 ≥800） |

可用键名：a-z、0-9、标点、enter/esc/tab/space/backspace/delete/insert/home/end/pageup/pagedown/up/down/left/right/f1-f12/ctrl/shift/alt/super/capslock 等。

CLI：`agentdesk key "ctrl+v"` / `agentdesk key ctrl+l enter --gap-ms 800`

## type_text

| 参数 | 类型 | 说明 |
|---|---|---|
| `text` | string | 必填 |
| `mode` | string | `auto`（默认）/ `keys` / `paste` |
| `paste_key` | string | 粘贴快捷键，默认 `ctrl+v` |

auto：ASCII 且 ≤40 字符 → 按键（自动临时切 fcitx5 英文键盘）；否则 → 剪贴板粘贴并还原。

CLI：`agentdesk type --text 'hello' [--mode paste]`

## mouse

| 参数 | 类型 | 说明 |
|---|---|---|
| `action` | string | `move`（默认）/ `click` |
| `dx, dy` | int | 相对移动 |
| `x, y, absolute` | | 绝对移动（COSMIC 不可靠） |
| `button` | string | `left`（默认）/ `right` / `middle` |
| `count` | int | 点击次数 |

CLI：`agentdesk mouse move --dx 100 --dy 0` / `agentdesk mouse click --button left`

## clipboard

| 参数 | 类型 | 说明 |
|---|---|---|
| `action` | string | `get`（默认）/ `set` |
| `text` | string | set 时必填 |

CLI：`agentdesk clip get` / `agentdesk clip set '文本'`

## wait_for

| 参数 | 类型 | 说明 |
|---|---|---|
| `text` | string | 等 UI 树中出现该文本 |
| `window` | string | 等窗口标题出现（可与 text 组合） |
| `timeout_ms` | int | 默认 15000 |
| `interval_ms` | int | 默认 500 |

CLI：`agentdesk wait --text 完成 --timeout-ms 20000`

返回：`{found, result:{kind:"Element"|"Window", ...}}`；等待到的 Element 快照会落盘，可直接 `ui_click`。
