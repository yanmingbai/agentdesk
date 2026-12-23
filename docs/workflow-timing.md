# 操作流程与耗时画像

一次典型的「看屏幕 → 操作 → 再看结果」闭环中，各环节做了什么、怎么实现、各花多少时间。静态分层与协议细节见 [architecture.md](architecture.md)，参数说明见 [tools.md](tools.md)。

实测环境：Pop!_OS 26.04（COSMIC）、Wayland、release 构建、hyperfine 多次取均值；桌面负载为 Chrome + Clash Verge（无障碍树约 300 个有效节点）。数据采集于 2026-12-21，界面复杂度不同数字会浮动，量级关系不变。

---

## 一、观测路径（理解屏幕）

### windows — 8ms

列出应用与顶层窗口。实现：AT-SPI Registry `GetChildren` 枚举应用 → 每个应用取前 20 个子节点的 role/name/extents/state。串行 D-Bus 调用，但节点少（每应用 ≤20），整体毫秒级。适合操作前确定目标应用与窗口。

### ui_snapshot — 95ms（优化前 196ms）

读取无障碍 UI 树，返回结构化控件列表。实现（`a11y.rs::snapshot`）：

1. 按应用过滤后，从应用子节点起**按层 BFS**；
2. 每层最多 **16 个节点并发**抓取（JoinSet，共享一条 D-Bus 连接）；
3. 单节点内**两阶段并发**：
   - 第一阶段 `tokio::join!` 同时取 role/name/state——role 为空或 defunct 的死节点（如 Chromium 内部占位节点）到此挡掉；
   - 第二阶段对存活节点并发取 actions/extents/text/children。
4. 保留节点的 `{bus, path, role, name}` 落盘为快照映射（10 分钟 TTL），`element_id` 由此解析；
5. `shortcuts` 字段：`GetActions` 三元组的 keybinding 归一化为 key 工具语法（`<Alt>F;` → `alt+f`），GTK 的 `;;` 占位垃圾被过滤；
6. MCP 输出默认走紧凑 DSL（`format_snapshot_dsl`）：头部一行 + 每有效节点一行，短 id 免前缀（回传时自动配对最近快照），无信息节点不输出；实测同场景 JSON 42.5KB → DSL 6.1KB。`format=json` 保留完整结构供调试，CLI 恒为 JSON。

> **两阶段的由来**：Chromium 的占位节点对 `Action.GetActions` 完全不响应，若在第一阶段前就并发发出，会吃满单次调用 1500ms 的超时上限。先用 role/state 挡死节点，正是复现旧串行版的安全语义。排查此类问题可设 `AGENTDESK_LOG=1`，超过 400ms 的调用会打印慢日志。

### screenshot（全屏）— 232ms

实现：调 `cosmic-screenshot` 落盘 → image crate 解码 → JPEG q82 重编码返回。窗口截图为先经无障碍树拿 frame bbox 再像素裁剪，耗时与全屏相当。

### 观测输出的模型侧成本（真正的瓶颈）

| 输出 | 体积 | 模型消化耗时 |
|---|---|---|
| 全量 snapshot（JSON） | 约 42KB（≈1 万+ token） | 每轮数秒 |
| 全量 snapshot（默认 DSL） | 约 6KB（压缩 ~7 倍，含 bounds 约 7.3KB） | 约 1 秒 |
| 全屏截图（JPEG） | 数百 KB 图像 | 视觉编码+推理，比文本更慢 |
| 过滤后的 snapshot（app/query） | 几 KB | 亚秒级 |

工具执行是毫秒级，**模型阅读观测输出并决策是秒级**——整条链路 99% 的等待发生在这一段。

---

## 二、执行路径（操作界面）

### ui_click — 约 10–20ms（估算，未单独计时）

不注入坐标、不弹权限门，全程 4–6 次 D-Bus 往返：

1. `resolve_element`：从落盘快照解析 `{bus, path, role, name}`（本地文件读取）；
2. **观测绑定校验**：实时取当前 role/name 与快照比对，不一致即拒绝并提示重新 snapshot（`force=true` 跳过）；
3. `element_action`：`GetActions` 按 click→press→activate→toggle→open→jump→show menu 选动作，`DoAction` 执行；失败则 `GrabFocus` + 80ms 后重试一次。

### ui_set_text — 无障碍路径约 10ms；粘贴回退约 +700ms

优先 `EditableText.SetTextContents` 一次调用完成；失败回退为 `GrabFocus` + 120ms 等待 + 剪贴板粘贴（内含 80ms/500ms 固定等待），回退路径受权限门约束。

### key / type_text — 注入约 10ms；权限门视状态 0 或数秒

- 前置：全局急停检查 + **输入权限门**（弹窗确认；用户接受后 5 分钟免询问窗口内直接放行，开销为 0）。
- `key`：组合键展开为 `码:1 码:0` 序列交 `ydotool key`（uinput 内核级注入）。
- `type_text` auto 选路：短 ASCII（≤40 字符）走 `ydotool type`（按 fcitx5 状态检测，当前输入法不是 `keyboard-*` 布局时临时切到当前组键盘布局，输完按原输入法名还原，切/还原各一次 `fcitx5-remote -s` + 120ms 固定等待，约 +130ms）；中文/长文本走剪贴板粘贴 + `ctrl+v` + 还原剪贴板，固定等待约 580ms。
- `ime`：约 10ms（2–3 次 `fcitx5-remote` 进程调用，DBus，直连 fcitx5；不弹权限门；`status` 不受急停限制）。

### mouse — 约 60ms/次点击，仅兜底

`ydotool mousemove/click`。COSMIC 下部分应用（尤其 libcosmic 系）不吃 uinput 注入的鼠标事件，故文档与返回信息均引导优先 `ui_click`。

---

## 三、耗时总表

| 环节 | 类别 | 实测/估算耗时 |
|---|---|---|
| windows | 观测 | 8ms |
| ui_snapshot（300 节点） | 观测 | 95ms |
| screenshot 全屏 | 观测 | 232ms |
| **模型读全量 snapshot 并决策** | **观测（模型侧）** | **数秒** |
| ui_click | 执行 | 10–20ms（估算） |
| ui_set_text（无障碍路径） | 执行 | ~10ms |
| ui_set_text（粘贴回退） | 执行 | ~700ms |
| key（免询问窗口内） | 执行 | ~10ms |
| type_text 粘贴模式 | 执行 | ~600ms |
| mouse click | 执行 | ~60ms |
| 权限门弹窗（无免询问窗口时） | 执行 | 取决于用户响应，最长 15s 超时 |

---

## 四、结论与省时间用法

**「理解屏幕」远比「执行操作」贵**，且贵在模型消化观测输出，而非工具本身。据此：

1. `ui_snapshot` 永远尽量带 `app` 或 `query` 过滤，输出可从 42KB 降到几 KB；
2. 目标控件带 `shortcuts`（菜单项居多）时，直接用 `key` 发送快捷键，跳过二次 snapshot 与 ui_click；
3. `max_nodes` 按需调小（默认 300）；
4. 截图只做兜底——同样内容优先用 UI 树文本表达；
5. 连续输入操作尽量安排在权限门免询问窗口（默认 5 分钟）内完成。
