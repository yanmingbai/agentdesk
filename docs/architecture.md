# 架构说明

## 分层

```
┌──────────────────────────────────────────────────┐
│ MCP 客户端（Qoder / Claude Code / Cline …）        │
│   JSON-RPC 2.0 over stdio                        │
├──────────────────────────────────────────────────┤
│ agentdesk-mcp（12 个工具，自有最小 MCP 实现）       │
│ agentdesk（CLI，等价能力，JSON 输出）              │
├──────────────────────────────────────────────────┤
│ agentdesk-core                                   │
│  a11y      AT-SPI 无障碍树（zbus 直连 a11y 总线）  │
│  capture   cosmic-screenshot + cosmic-randr      │
│  input     ydotool（uinput 内核级注入）           │
│  clipboard wl-clipboard                          │
│  store     快照持久化（element id 跨进程解析）     │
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
- 文本输入选路：短 ASCII → `ydotool type`（临时把 fcitx5 切到英文键盘，完成后切回）；中文/长文本 → 剪贴板粘贴（保存并还原原剪贴板内容）。
- 鼠标：uinput 只有相对移动，无光标查询；COSMIC 下部分应用不吃注入事件，故仅作兜底。

## 快照存储

- `ui_snapshot` 生成 `s<毫秒>-<pid>` 快照 id，元素路径形如 `0/2/1`（从应用根逐层索引）。
- 每元素存 `{bus, path, role, name}` 到 `~/.cache/agentdesk/snapshots/<id>.json`，供后续 `ui_click`（可能是另一个进程，如 CLI）解析。
- 10 分钟 TTL；最多保留 40 个快照。

## MCP 协议层

- 自有最小实现（`agentdesk-mcp/src/main.rs`）：逐行 JSON-RPC 2.0，支持 `initialize` / `ping` / `tools/list` / `tools/call`，请求并发处理（stdout 加锁）。
- stdio 输出纯协议数据；调试日志走 stderr（`AGENTDESK_LOG=1`）。
- 工具执行错误以 `isError:true` 的 content 返回（而非 JSON-RPC 错误），便于智能体读取原因并自我纠错。
