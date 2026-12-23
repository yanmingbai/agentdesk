# 工具参考

所有工具在 MCP（`agentdesk-mcp`）与 CLI（`agentdesk`）中能力一致；MCP 参数名即 JSON 字段，CLI 见各节。

约定：`element_id` 形如 `s1712345678-1234:a1/0/2`，由 `ui_snapshot` 返回，10 分钟内有效；也接受不带前缀的短路径（如 `a1/0/2`），自动配对最近一次快照。

---

## 输入权限门（key / type_text / mouse 前置）

所有键鼠注入（`key`、`type_text`、`mouse`）在真正执行前会弹出确认窗（`agentdesk-gate`，layer-shell 置顶、不抢键盘焦点）：

- **接受**：放行本次操作；**拒绝**：工具返回错误；**等待**：窗口收起为顶部小浮窗（可拖动），倒计时继续；**拒绝并停止**：拒绝本次并写入全局急停标志，提示窗以退出码 2 关闭
- **同意后免询问**：用户点一次「接受」后，接下来 `trust_secs` 秒内（`trust_enabled` 默认开启、默认 300 秒即 5 分钟）新的输入请求直接放行、不再弹窗；弹窗底部提示「接受后 N 分钟内不再询问」；超时自动同意不算用户同意，不会开启窗口；`agentdesk gate stop` 急停会立即作废已有窗口
- 超时未操作按配置的默认动作（同意/拒绝）执行；多个并发请求自动排队，一次只弹一个（排队期间前一个已被同意则直接命中免询问窗口）
- 弹窗期间每秒检查一次全局急停：若外部（如 `agentdesk gate stop`）已置急停，弹窗自动按拒绝退出；即使已获批准，检查到急停也不放行
- 窗口左上角齿轮：展开设置面板，可直接切换超时默认动作、加减等待时间（5 秒步进，5–300s）、开关「同意后免询问」并调节时长（1 分钟步进，1–60 分钟；关闭时时长行置灰），改动即时写入 config.toml 并让当前倒计时按新时长重新计时
- `ui_click` / `ui_focus` / `ui_set_text` 等无障碍动作不经过权限门，但受全局急停约束（见下节）

配置 `~/.config/agentdesk/config.toml`：

```toml
[gate]
enabled = true        # 临时关闭：AGENTDESK_GATE=0
timeout_secs = 15     # 超时秒数
default_action = "reject"   # 超时默认：accept 或 reject
trust_enabled = true  # 同意一次后在免询问时长内不再弹窗
trust_secs = 300      # 免询问时长（秒），默认 5 分钟

[ui]
language = "zh"       # 界面语言：zh 或 en；AGENTDESK_LANG 可临时覆盖
```

CLI：`agentdesk config get`（`trust` 字段显示当前是否处于免询问窗口及剩余秒数）；`agentdesk config set gate.timeout_secs 30`（支持 gate.enabled / gate.timeout_secs / gate.default_action / gate.trust_enabled / gate.trust_secs / ui.language）；`agentdesk config ui` 打开独立的图形设置窗（等价于请求弹窗里的齿轮面板，无需等待请求；安装器同时提供应用菜单「agentdesk 设置」入口）。界面语言在设置面板里用下拉框切换，即时生效；安装器首次安装时也会询问（非交互安装默认中文）。免询问窗口标志文件默认 `~/.cache/agentdesk/gate-trust`（JSON：`{granted_ms, expires_ms}`），`AGENTDESK_TRUST_FLAG` 可改路径。

## 全局急停

| 工具 | 说明 |
|---|---|
| `session_stop` | 写入急停标志（无需参数）。之后 `key` / `type_text` / `mouse` / `ime` 切换（`status` 查询除外）/ `ui_click` / `ui_focus` / `ui_set_text` 与粘贴回退全部立即被拒（含正在排队或倒计时的权限门请求），返回中英文提示。用户要求停下或发现操作偏离目标时立即调用 |
| `session_resume` | 删除急停标志，恢复正常流程（无需参数） |

CLI：`agentdesk gate stop` / `agentdesk gate resume`（等价）。停止标志文件默认 `~/.cache/agentdesk/input-stopped`（JSON：`{stopped_ms, reason}`），`AGENTDESK_STOP_FLAG` 可改路径；标志存在即生效（fail-closed），与权限门是否启用无关。权限窗的「拒绝并停止」按钮等价于拒绝当前请求 + `session_stop`。

返回：`session_stop` → `{ok, stopped:true, path, note}`；`session_resume` → `{ok, stopped:false, was_stopped}`。

## 观测绑定校验（ui_click / ui_focus / ui_set_text 前置）

这三个工具（CLI `click` / `focus` / `set-text`）执行前会按快照记录（bus/path）读取目标节点**当前**的 role 与 name：

- 节点已不可访问（空 / 已关闭）→ 拒绝：`观测绑定校验失败：元素 <role>「<name>」已无法访问…请重新 ui_snapshot`
- 当前 role/name 与快照不一致 → 拒绝：`快照为 <旧>，当前为 <新>——界面已变化。请重新 ui_snapshot；若该元素名称本身是动态的，可传 force=true 跳过校验`
- `force: true`（CLI `--force`）：跳过校验（仅用于元素名称天然动态变化的场景）

`highlight` 用 `element_id` 定位时同样做此校验（可传 `force`）。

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
| `app` | string | 应用名子串（chrome/qoder/cosmic-files…）；显式传入时忽略 `scope` |
| `window` | string | 窗口标题子串 |
| `query` | string | 按名称/角色/内容过滤（不区分大小写） |
| `scope` | string | `focused`（默认，只扫当前聚焦应用）或 `all`；找不到焦点应用时自动回退全量并在头行标 `| scope: all_fallback`；仅 MCP |
| `max_nodes` | int | 默认 300 |
| `max_depth` | int | 默认 14 |
| `include_unnamed` | bool | 默认 false，包含无名节点 |
| `format` | string | `dsl`（默认，紧凑文本）或 `json`（完整结构，调试用）；仅 MCP，CLI 恒为 JSON |
| `include_bounds` | bool | 默认 false；DSL 行尾附 `@x,y,w,h` 屏幕坐标（需要 highlight 或空间判断时开）；仅 MCP |
| `diff_from` | string | 增量模式：`"latest"` 与最近一次快照对比，或传具体 `snapshot_id`；仅 MCP、仅 `format=dsl` 生效 |

CLI：`agentdesk snapshot --app chrome --query 保存`

**DSL 返回**（默认，体积约为 JSON 的 1/5）：

```text
#s <snapshot_id> | apps: <app1, app2> | scanned: <n>[ | trunc: true][ | scope: focused][ | a11y_sparse: true hint: use screenshot]
<短id> <role> "<name>"[ label:"<关联标签>"][ ="<value>"][ [states,…]][ act:<动作,…>][ key:<快捷键,…>][ @x,y,w,h]
```

- **短 id**：去掉 `<snapshot_id>:` 前缀的路径（如 `a2/0/1`），可直接回传给 ui_click / ui_set_text / ui_focus / highlight——解析时自动配对最近一次落盘快照；完整形式 `<snapshot_id>:<短id>` 同样有效
- `scope: focused`：本次只扫了当前聚焦应用（默认行为）；跨应用需显式传 `scope: "all"`。`scope: all_fallback` 表示找不到焦点应用、已自动回退全量。注意：焦点判定依赖顶层窗口的 focused/active 状态，GTK 应用（GNOME 系）可用；**COSMIC 桌面与 Chromium 系应用的顶层窗口通常不带该状态**，此时多以 all_fallback 生效，需要收敛请显式传 `app`
- `label:"…"`：无名输入框（entry/text/combo box/password text）自动关联的同级相邻 label/static 文本；原始 `name` 不改写，观测绑定校验不受影响
- `a11y_sparse: true`：有效节点 ≤3，界面可能自绘（游戏/Canvas）或未暴露无障碍树，请改用 screenshot 兜底
- `="…"`：文本内容（换行/引号已转义为 `\n` `\"`）；`[…]`：状态子集；`act:`：有效动作名（空串与 GTK `;;` 占位垃圾已过滤）；`key:`：归一化快捷键（可直接交给 key 工具，见下）；`@`：仅 include_bounds 时输出
- 完全无信息的节点（无名、无值、无有效动作、无快捷键、无状态）不输出，但仍在落盘映射里可解析

**增量 diff**（`diff_from`）：每次 DSL 快照的有效节点列表随快照落盘（`<id>.dsl.json`，同一 10 分钟 TTL 清理）。传 `diff_from` 时以短 id 为键对比，只返回变化：

```text
#diff <prev_id> -> <curr_id> | +<新增数> -<删除数> ~<变更数>
+ <新增节点行>
- <短id> <role> "<name>"
~ <变更后节点行>
```

- 无任何变化时只返回一行 `#diff … | no change`
- 变更行数超过当前节点数的 70%（多为切窗口/标签页）自动回退全量 DSL，首行追加 `| fallback: full`
- 指定的旧快照不存在、已过期或当时输出的是 JSON，同样回退全量并标 `| fallback: missing_prev`，不报错

**JSON 返回**（`format=json`）：`{snapshot_id, apps, scanned, truncated, nodes:[{id, role, name, value?, bbox?, actions?, shortcuts?, states?, depth}]}`

`shortcuts` 为元素自带的快捷键（来自 AT-SPI `GetActions` 的 keybinding 字段，已归一化为 key 工具语法，如 `ctrl+o`）：形如 `[{action, key}]`。菜单项带快捷键时可直接用 key 工具发送，省去二次 snapshot 与 ui_click。

## ui_click

**执行类工具自动 diff**（`ui_click` / `ui_set_text` / `key` / `type_text`，仅 MCP）：动作成功后默认做**稳定轮询**——初始等 40ms，之后每 60ms 采样一次目标应用（基准快照仅含单应用时限定该应用提速）的 DSL 行集合，「相比基准已变化且连续两次采样一致」即提前结束；`diff_wait_ms`（默认 500，钳 0–1000）是等待上限，超时用最后一次采样正常出 diff（可能 no change）。`wait_stable=false` 退回固定等待。`expect_text`（ui_click/key 暴露，四个工具都接受）传入文本后，轮询提前结束条件改为「快照包含该文本」。随后与原成功摘要空一行拼接 `#diff`（格式见上节）——「操作 → 看结果」合并为一次调用，无需再紧跟 `ui_snapshot`。`return_diff=false` 跳过额外快照（连续盲打或无需观察的中间步骤）。无基准（此前没有 DSL 快照）时静默跳过；diff 拉取失败只在末尾附一行 `diff_error: …`，不影响已成功的动作。diff 用的新快照正常落盘，其短 id 可直接用于后续 ui_click。

| 参数 | 类型 | 说明 |
|---|---|---|
| `element_id` | string | 必填 |
| `action` | string | 指定动作名；缺省按 click→press→activate→toggle→open 选择 |
| `force` | bool | 默认 false；跳过观测绑定校验 |
| `return_diff` | bool | 默认 true；成功后自动附带 #diff |
| `wait_stable` | bool | 默认 true；稳定轮询（false 时固定等待 diff_wait_ms） |
| `diff_wait_ms` | int | 默认 500；等待上限（0–1000），稳定即提前返回 |
| `expect_text` | string | 可选断言；快照出现该文本即提前结束轮询 |

执行前做观测绑定校验（见上节）。CLI：`agentdesk click '<element_id>' [--action press] [--force]`（CLI 不带自动 diff）

## ui_focus

| 参数 | 类型 | 说明 |
|---|---|---|
| `element_id` | string | 必填 |
| `force` | bool | 默认 false；跳过观测绑定校验 |

CLI：`agentdesk focus '<element_id>' [--force]`

## ui_set_text

| 参数 | 类型 | 说明 |
|---|---|---|
| `element_id` | string | 必填 |
| `text` | string | 必填 |
| `paste_key` | string | 粘贴快捷键，默认 `ctrl+v`；终端用 `ctrl+shift+v` |
| `force` | bool | 默认 false；跳过观测绑定校验 |
| `return_diff` | bool | 默认 true；成功后自动附带 #diff |
| `wait_stable` | bool | 默认 true；稳定轮询（false 时固定等待 diff_wait_ms） |
| `diff_wait_ms` | int | 默认 500；等待上限（0–1000） |

先试 `EditableText.SetTextContents`，失败则聚焦 + 剪贴板粘贴（自动还原原剪贴板）。

CLI：`agentdesk set-text '<element_id>' --text '你好' [--force]`

## highlight

在屏幕上叠加醒目矩形框 + 文字标签，用于向用户展示「要看/要点哪里」。不需要权限门。

| 参数 | 类型 | 说明 |
|---|---|---|
| `bbox` | object | `{x,y,width,height}`，逻辑屏幕坐标（与 `ui_snapshot` / `windows` 返回的 bbox 一致）；与 `element_id` 二选一 |
| `element_id` | string | 来自 `ui_snapshot` 的元素 id：实时读取元素当前坐标，并做观测绑定校验 |
| `text` | string | 标签文字；`element_id` 时缺省为元素名（无名时显示 `[role]`） |
| `duration_ms` | int | 显示时长，默认 2500，钳制在 500–60000 毫秒，到时自动关闭 |
| `force` | bool | 默认 false；`element_id` 时跳过观测绑定校验 |

CLI：`agentdesk highlight --element-id '<element_id>' [--text "点这里"] [--duration-ms 3000] [--force]` 或 `agentdesk highlight --x 100 --y 200 --width 300 --height 40 --text "这里"`

返回：`{ok, highlight:{rect:{x,y,width,height}, text?, duration_ms, pid}, note}`。

实现要点：由 `agentdesk-gate --highlight` 全屏透明 layer-shell 覆盖层绘制（框所在显示器，按缩放换算物理像素），鼠标穿透、不抢键盘焦点；标注进程在 `~/.cache/agentdesk/highlights/<pid>.pid` 登记。`screenshot` / `shot` 截图前向标注进程发 SIGUSR1 隐藏、截完发 SIGUSR2 恢复（约 140ms），因此 agentdesk 自己截的图里不会出现标注。

坐标换算：`element_id` 时读取元素实时 extents；若该应用的 AT-SPI `ToolkitName` 为 `Chromium`（Chrome / Electron / Qoder 等）且所有启用显示器缩放一致（>1），会把其上报的物理像素坐标除以缩放比换算为逻辑坐标后再绘制。注意 `ui_snapshot` 返回的 Chromium 元素 bbox 仍是物理像素，手动传 `bbox` 时请用已换算的逻辑坐标（GTK/Qt 应用与 `windows` 的窗口 bbox 本身即逻辑坐标）。

## key

| 参数 | 类型 | 说明 |
|---|---|---|
| `keys` | string \| string[] | `"ctrl+v"` 或 `["ctrl+l","enter"]` |
| `gap_ms` | int | 多步间隔，默认 800（展开弹层后建议 ≥800） |
| `dry_run` | bool | 默认 false；只做参数校验并返回执行计划，不注入、不弹权限门 |
| `return_diff` | bool | 默认 true；成功后自动附带 #diff（连续盲打建议关） |
| `wait_stable` | bool | 默认 true；稳定轮询（false 时固定等待 diff_wait_ms） |
| `diff_wait_ms` | int | 默认 500；等待上限（0–1000） |
| `expect_text` | string | 可选断言；快照出现该文本即提前结束轮询（仅 key 在文档中列出，四个执行工具均接受） |

可用键名：a-z、0-9、标点、enter/esc/tab/space/backspace/delete/insert/home/end/pageup/pagedown/up/down/left/right/f1-f12/ctrl/shift/alt/super/capslock 等。

CLI：`agentdesk key "ctrl+v"` / `agentdesk key ctrl+l enter --gap-ms 800` / `agentdesk key "ctrl+v" --dry-run`

dry_run 返回：`{ok:true, dry_run:true, would:{tool:"key", keys, sequences, gap_ms, target_window:{app,title}|null, input_stopped}, note}`。

## type_text

| 参数 | 类型 | 说明 |
|---|---|---|
| `text` | string | 必填 |
| `mode` | string | `auto`（默认）/ `keys` / `paste` |
| `paste_key` | string | 粘贴快捷键，默认 `ctrl+v` |
| `dry_run` | bool | 默认 false；只返回将采用的模式、字符数与目标窗口，不注入、不改剪贴板、不弹权限门 |
| `return_diff` | bool | 默认 true；成功后自动附带 #diff（连续盲打建议关） |
| `wait_stable` | bool | 默认 true；稳定轮询（false 时固定等待 diff_wait_ms） |
| `diff_wait_ms` | int | 默认 500；等待上限（0–1000） |
| `expect_text` | string | 可选断言；快照出现该文本即提前结束轮询（仅 key 在文档中列出，四个执行工具均接受） |

auto：ASCII 且 ≤40 字符 → 按键（按键路径在 fcitx5 当前输入法不是键盘布局、如 `wowtype`/`pinyin` 时，自动临时切到当前组的键盘布局，输完按原输入法名还原；已是键盘布局则不动）；否则 → 剪贴板粘贴并还原。

CLI：`agentdesk type --text 'hello' [--mode paste] [--dry-run]`

dry_run 返回：`would:{tool:"type_text", mode, chars, paste_key, target_window, input_stopped}`。

## ime

输入法（fcitx5）状态查询与中英文切换：直接走 `fcitx5-remote`（DBus），不注入键盘、不弹权限门、结果可查；切换类动作（`status` 除外）受全局急停约束。

| 参数 | 类型 | 说明 |
|---|---|---|
| `action` | string | `status`（默认）/ `toggle` / `en` / `zh` / `set` |
| `name` | string | `action=set` 时的输入法名（`fcitx5-remote -s`），如 `keyboard-us` / `pinyin` / `wowtype` |

- `status`：返回 `{available, state, im, keyboard_layout}`。`state` 是 `fcitx5-remote` 状态数（0=关闭 1=inactive 2=active）；**注意状态数不能判断中英文**（`pinyin` 等中文引擎也可能是 2），看 `im` 与 `keyboard_layout`：`true`=键盘布局、字母直接进应用；`false`=会被输入法候选拦截。
- `en`：切到当前输入法组的键盘布局（`profile` 的 `DefaultIM` 是 `keyboard-*` 用它，否则按 `Default Layout` 拼 `keyboard-<layout>`，兜底 `keyboard-us`）；已是键盘布局则不动（`changed:false`）。
- `zh`：切到当前组内首个非键盘输入法（如 `wowtype`）；已是输入法引擎则不动。
- `toggle`：等同 `fcitx5-remote -t`（active/inactive 互换，等价 Ctrl+Space）。多输入法组里 active 目标可能是上次选中的输入法（如 `pinyin`），**不保证一定是英文**；确定中英文请用 `en` / `zh`。
- `set`：按输入法名切换；会改变用户 Ctrl+Space 的切换目标（如 `-s pinyin` 后 Ctrl+Space 在 `wowtype`/`pinyin` 间切换）。
- 切换输入法**不要用 `key "ctrl+space"` 注入**：实测 COSMIC + GTK fcitx 模块下 fcitx5 收到并消费了组合键但不切换状态。

CLI：`agentdesk ime`（status）/ `agentdesk ime toggle` / `agentdesk ime en` / `agentdesk ime zh` / `agentdesk ime set --name pinyin`

返回：`status` → `{ok:true, action:"status", status:{available, state, im, keyboard_layout}}`；其余动作多一个 `changed`（本次是否真的改变了 `im`/`state`）。

## mouse

| 参数 | 类型 | 说明 |
|---|---|---|
| `action` | string | `move`（默认）/ `click` |
| `dx, dy` | int | 相对移动 |
| `x, y, absolute` | | 绝对移动（COSMIC 不可靠） |
| `button` | string | `left`（默认）/ `right` / `middle` |
| `count` | int | 点击次数 |
| `dry_run` | bool | 默认 false；只校验并返回动作摘要，不注入、不弹权限门 |

CLI：`agentdesk mouse move --dx 100 --dy 0` / `agentdesk mouse click --button left`（可加 `--dry-run`；负坐标写法如 `--dy -5`、`--x -100` 可直接传）

dry_run 返回：`would:{tool:"mouse", action, ...(dx/dy 或 absolute+x/y 或 button/count), target_window, input_stopped}`。`click` 在 dry_run 下仍会校验 button 名；`move --absolute` 仍要求提供 x/y。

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
