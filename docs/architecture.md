# 架构说明

## 分层

```
┌──────────────────────────────────────────────────┐
│ MCP 客户端（Qoder / Claude Code / Cline …）        │
│   JSON-RPC 2.0 over stdio                        │
├──────────────────────────────────────────────────┤
│ agentdesk-mcp（16 个工具，自有最小 MCP 实现）       │
│ agentdesk（CLI，等价能力，JSON 输出）              │
├──────────────────────────────────────────────────┤
│ agentdesk-core                                   │
│  a11y      AT-SPI 无障碍树（zbus 直连 a11y 总线）  │
│  capture   cosmic-screenshot + cosmic-randr      │
│  input     ydotool（uinput 内核级注入）           │
│  clipboard wl-clipboard                          │
│  store     快照持久化（element id 跨进程解析）     │
│  gate      输入权限门（配置/排队/急停标志）        │
│  highlight 屏幕高亮标注（gate --highlight 浮层）   │
│  env/doctor 环境探测与自检                        │
└──────────────────────────────────────────────────┘
```

设计原则：**语义操作优先，像素操作兜底**。智能体先拿结构化控件树（`ui_snapshot`），用文本与动作完成操作；只有树不可用时才截图/坐标准注入。

## 为什么是 AT-SPI 主路径

- 跨应用通用：Chromium（Chrome/Qoder 等 Electron）、GTK、Qt 都会向 AT-SPI 注册；COSMIC 原生应用覆盖有限（见限制）。
- 语义稳定：按钮以"名称+角色+动作"存在，不随窗口移动/缩放/主题变化。
- 省 token：一屏控件树过滤后通常只有几百 token，截图喂视觉模型则是数量级更贵。
- 无坐标依赖：绕开 Wayland 光标不可查询、鼠标注入不可靠的系统级限制。

## AT-SPI 实现要点

- 通过会话 D-Bus 上的 `org.a11y.Bus.GetAddress` 拿到无障碍总线私有地址，`zbus` 直连。
- 注册表根对象 `org.a11y.atspi.Registry` `/org/a11y/atspi/accessible/root` 的 `GetChildren` 返回所有应用；逐层 `GetChildren` 遍历。
- 节点信息来自 `org.a11y.atspi.Accessible`（GetName/GetRoleName/GetState）、`Component`（GetExtents/GrabFocus）、`Action`（GetActions/DoAction）、`EditableText`（SetTextContents）、`Text`（GetText）。
- 每个远程调用带 1.5s 超时；单节点失败跳过，不阻塞整体遍历。
- 遍历节点数上限 300（可调），超出置 `truncated=true`。
- 未启用（`org.a11y.Status.IsEnabled=false`）时自动启用并等待 300ms。

## 截图后端

- 主后端：`cosmic-screenshot --interactive=false --modal=false --notify=false --save-dir <dir>`，输出到临时目录后由 image crate 解码。
- 显示器几何来自 `cosmic-randr list` 解析（去 ANSI、Position/Scale/current mode）。
- 窗口截图 = 无障碍树找到 frame bbox → 整屏截图 → 像素裁剪。
- 输出默认 JPEG q82 压缩；`max_width` 可等比缩小。文件同时落盘（返回路径）。

## 键鼠注入

- `ydotool`（uinput 内核级），Wayland 全桌面通用；`ydotoold` 需运行且 `/dev/uinput` 可写（Pop!_OS 对已登录用户默认有 uaccess ACL）。
- 组合键解析为 `码:1 码:0` 序列，修饰键先按后放。
- 文本输入选路：短 ASCII → `ydotool type`（按 fcitx5 状态检测：当前输入法不是 `keyboard-*` 布局时，临时切到当前组键盘布局，输完按原输入法名还原）；中文/长文本 → 剪贴板粘贴（保存并还原原剪贴板内容）。
- 输入法切换：`ime` 工具 / CLI 通过 `fcitx5-remote`（DBus）查询状态与中英切换（`en`/`zh`/`toggle`/`set`），不注入键盘、不弹权限门；键盘布局名与中文输入法名从 `~/.config/fcitx5/profile` 当前组解析（`DefaultIM` / `Default Layout` / 组内 Items 首个非 `keyboard-*`），`type_text` 按键路径复用同一套逻辑。
- 鼠标：uinput 只有相对移动，无光标查询；COSMIC 下部分应用不吃注入事件，故仅作兜底。
- 预演：`key` / `type_text` / `mouse` 的 `plan_keys` / `plan_type` / `mouse_button_code` 只做解析与校验，返回执行计划，不触碰 ydotool/剪贴板/权限门。

## 快照存储

- `ui_snapshot` 生成 `s<毫秒>-<pid>` 快照 id，元素路径形如 `0/2/1`（从应用根逐层索引）。
- 每元素存 `{bus, path, role, name}` 到 `~/.cache/agentdesk/snapshots/<id>.json`，供后续 `ui_click`（可能是另一个进程，如 CLI）解析。
- 10 分钟 TTL；最多保留 40 个快照。

## 观测绑定校验

- `ui_click` / `ui_focus` / `ui_set_text`（以及 `highlight` 的 `element_id` 路径）在动作前按 `{bus, path}` 读取节点实时的 role 与 name，与 `StoreEntry` 比对。
- role 为空（节点已关闭或不可访问）或 role/name 不一致 → 拒绝并提示重新 `ui_snapshot`；`force: true` 可跳过（用于名称天然动态的控件）。
- 该检查在全局急停检查之后执行（急停优先拒绝，不依赖快照状态）。

## 全局急停

- 标志文件：`~/.cache/agentdesk/input-stopped`（`AGENTDESK_STOP_FLAG` 可覆盖），写入 `{stopped_ms, reason}`（原子写：tmp + rename）；存在即生效。
- 入口：CLI `agentdesk gate stop|resume`、MCP `session_stop|session_resume`、权限窗「拒绝并停止」按钮。
- 生效点（全部 fail-closed）：`gate::ensure_input_allowed` 在排队前、拿到锁后、弹窗批准后各查一次；`ui_click` / `ui_focus` / `ui_set_text` 与粘贴回退前走 `ensure_not_stopped`；`agentdesk-gate` 弹窗 30ms 轮询标志，检测到后按拒绝（退出码 2）自我关闭。
- `dry_run` 计划里的 `input_stopped` 字段仅报告状态，不执行注入。

## 屏幕高亮标注

- `highlight` 选 `agentdesk-gate --highlight --x --y --width --height --text --duration-ms` 独立进程绘制（core `highlight` 模块），无需权限门。
- 布局：框所在的显示器上建 Layer::Overlay 全屏透明 surface（四边锚定 + `set_exclusive_zone(-1)` 抵消面板/dock 的 exclusive zone，`KeyboardMode::None`）；坐标按显示器缩放从逻辑坐标换算为物理像素；GtkFixed 内画圆角矩形（amber 描边），标签按测量尺寸排版并夹在屏幕内，鼠标穿透（空 input shape region）。不支持 layer-shell 时降级为置顶普通窗口。
- 生命周期：`duration_ms`（500–60000，默认 2500）到期自动关闭；SIGTERM/SIGINT 优雅清理；进程以 `<pid>.pid` 登记到 `~/.cache/agentdesk/highlights/`，发信号前用 `/proc/<pid>/cmdline` 校验确为 `agentdesk* --highlight` 进程，避免 PID 复用误伤。
- 与截图协同：`capture::screenshot` 在调用 cosmic-screenshot 前向所有已登记标注发 SIGUSR1（隐藏），等待 140ms，截完发 SIGUSR2（恢复）；因此 agentdesk 自己的截图不含标注。
- `element_id` 定位：做观测绑定校验，实时 `GetExtents` 取坐标（不读快照里的旧 bbox），尺寸为 0 时拒绝；标签缺省为元素名（无名时 `[role]`），显式 `text` 优先。
- 坐标空间：Chromium/Electron 系（AT-SPI `Application.ToolkitName` 为 `Chromium`）在缩放显示器上上报物理像素，`show_for_element` 探测到该工具包且所有启用显示器缩放一致（>1）时除以缩放比换算为逻辑坐标；GTK/Qt 等按逻辑坐标原样使用。

## MCP 协议层

- 自有最小实现（`agentdesk-mcp/src/main.rs`）：逐行 JSON-RPC 2.0，支持 `initialize` / `ping` / `tools/list` / `tools/call`，请求并发处理（stdout 加锁）。
- stdio 输出纯协议数据；调试日志走 stderr（`AGENTDESK_LOG=1`）。
- 工具执行错误以 `isError:true` 的 content 返回（而非 JSON-RPC 错误），便于智能体读取原因并自我纠错。
