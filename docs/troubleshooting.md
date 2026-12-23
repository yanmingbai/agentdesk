# 故障排查

先跑一遍自检，多数问题它会把结论直接写出来：

```bash
agentdesk doctor --fix --pretty
```

`--fix` 会启用 AT-SPI（用户态操作，无副作用）。下面按症状归类。

## 键盘/文本注入无效（ydotool）

**症状**：`key`、`type` 返回 ok 但目标应用没反应。

1. 确认 `ydotoold` 在运行且 socket 可见：
   ```bash
   pgrep -a ydotoold
   ls -l "${YDOTOOL_SOCKET:-$XDG_RUNTIME_DIR/.ydotool_socket}"
   ```
   两者必须存在且 socket 属主是当前用户。`install.sh` 会在 `/dev/uinput` 可写时自动建一个用户级 `ydotoold.service`。
2. `/dev/uinput` 权限：
   ```bash
   test -w /dev/uinput && echo writable || echo "需要处理权限"
   ```
   处理方式：`sudo usermod -aG input $USER` 后重新登录，并写 udev 规则
   `/etc/udev/rules.d/60-uinput.rules`：
   ```
   KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"
   ```
   或者以 root 启动：`sudo ydotoold --socket-path=$XDG_RUNTIME_DIR/.ydotool_socket --socket-perm=0600`。
3. 输入法拦截：fcitx5 的输入法引擎会吞掉 `ydotool type` 的字母。agentdesk 的 `type` 命令按 `fcitx5-remote -n` 状态检测（当前不是 `keyboard-*` 布局、如 `wowtype`/`pinyin` 时）自动临时切到当前组键盘布局，输完按原输入法名还原；如果中途被中断导致输入法停在非预期状态，用 `agentdesk ime status` 查看、`agentdesk ime zh` / `agentdesk ime en` 手动切换（或 `fcitx5-remote -s pinyin`）。切中英文不要用 `key "ctrl+space"` 注入：实测 COSMIC + GTK fcitx 模块下 fcitx5 会消费组合键但不切换。
4. 焦点不对：注入发往当前焦点窗口。先用 `agentdesk focus <element_id>` 或 `ui_click` 把焦点弄对。

## 鼠标移动/点击无效

**这是 Wayland 已知限制**，不是配置问题：COSMIC 等合成器不处理 ydotool 的鼠标事件（libinput 层面没有可注入的设备）。`mouse` 工具保留为兜底，成功率因应用而异。

正确做法是用无障碍动作，不碰坐标：

```bash
agentdesk snapshot --window "目标窗口" --query "保存"   # 找到按钮
agentdesk click "<element_id>"                            # 走 Action，不走鼠标
```

## AT-SPI 树是空的 / 看不到某个应用

1. 无障碍开关：`gsettings get org.gnome.desktop.interface toolkit-accessibility` 应为 `true`；`agentdesk doctor --fix` 会处理。
2. 应用要在 AT-SPI 启用**之后**启动才会注册。老应用重启一下。
3. Chromium/Electron 应用默认可能不暴露完整树，启动时加 `--force-renderer-accessibility`。
4. 部分 Flatpak 应用需要 `--socket=session-bus` 等权限才能连无障碍总线。
5. 确认总线通了：
   ```bash
   gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
     --method org.a11y.Bus.GetAddress
   ```
   返回 `unix:path=/run/user/1000/at-spi/bus_1` 之类的地址即正常。

## 窗口 bbox 为 null

无障碍坐标依赖应用自己上报 `Component.GetExtents`。个别应用（尤其是 Electron）在窗口最小化或跨屏缩放时会上报 0。窗口截图对这类应用可能裁不准，改用整屏截图 + `bbox` 手裁。

## 截图失败 / 黑屏

1. `cosmic-screenshot --version` 可用性由 `doctor` 检查。
2. 截图依赖会话的 portal 权限，锁屏状态下不可截。
3. 保存目录被重定向：`cosmic-screenshot --save-dir` 是唯一输出途径，若系统有策略拦截，`agentdesk shot` 会报"未找到输出文件"。
4. 缩放显示器（scale ≠ 1）上，无障碍 bbox 与截图像素可能不一致，边界会被 `clamp` 截断，属于已知限制。

## 双屏坐标重叠

整屏截图是按坐标拼接的：每块显示器放在它自己的 `Position` 上。如果两块屏在逻辑坐标里重叠（例如 2560 宽的屏与 x=1707 起步的屏重叠 853px），拼接图的相应区域会被后绘制的屏覆盖。需要精确区域时用 `--x/--y/--width/--height` 直接给 bbox，或用 `window:` 目标。

## 快照 id 过期

`element_id` 形如 `s<毫秒>-<pid>:<路径>`，落盘在 `~/.cache/agentdesk/snapshots/`，TTL 10 分钟、最多保留 40 个。过期或应用重启后 id 失效，重新 `snapshot` 拿新 id 即可。界面可能已变化，操作前重新快照是最稳的。

## 观测绑定校验失败

**症状**：`ui_click` / `ui_focus` / `ui_set_text` / `highlight(element_id)` 报「观测绑定校验失败：…界面已变化」或「…已无法访问」。

- 说明从快照到现在界面变了（控件换名、换状态、开关弹层），这是防点错位的保护。重新 `ui_snapshot` 拿新的 `element_id`。
- 元素名称本身是动态的（如倒计时、动画文案、实时数值）才用 `force: true` / CLI `--force` 跳过校验。

## 全部操作被拒：全局急停生效中

**症状**：所有 `key` / `type_text` / `mouse` / `ui_click` / `ui_set_text` 立刻报「全局急停生效中，输入操作被禁止」（英文界面为 "Global emergency stop is active…"），权限窗还没弹就返回。

1. 查看标志：`cat ~/.cache/agentdesk/input-stopped`（含 `reason` 与 `stopped_ms`）。
2. 确认可以恢复后执行 `agentdesk gate resume`（MCP 工具 `session_resume`）；返回 `was_stopped:true` 即已解除。
3. 急停与权限门是否启用无关（`AGENTDESK_GATE=0` 下依然生效）；标志路径可用 `AGENTDESK_STOP_FLAG` 改。
4. 若权限窗正在倒计时时执行了 `agentdesk gate stop`，弹窗会在下一次轮询（约 1 秒内）自动按拒绝退出，审批不会放行。

## highlight 标注不显示 / 位置不对

1. 必须处于图形会话（有 `WAYLAND_DISPLAY`）且 `agentdesk-gate` 可执行（`AGENTDESK_GATE_BIN` 可指定）。浮层异常退出会直接报错并带退出码。
2. 坐标是**逻辑屏幕坐标**，与 `ui_snapshot` / `windows` 的 bbox 一致；有缩放（如 150%）时浮层内部自动换算物理像素。多屏时标注画在框所在的那块显示器上。
3. 默认 2.5 秒后自动关闭，`duration_ms` 可调到 60000；`text` 过长会自动换行并在屏幕内夹取。
4. 标注是鼠标穿透的 overlay：`agentdesk shot` 截图时它会自动隐藏、截完恢复，看不到标注属于正常；用系统截图（如 `cosmic-screenshot` 手动截）才能看到它。
5. 不用 layer-shell 的桌面环境会降级为置顶普通窗口，位置可能受面板影响。

## MCP 客户端里看不到工具

1. 手动验证服务器：
   ```bash
   printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}' \
     | agentdesk-mcp
   ```
   应返回 `serverInfo.name = agentdesk`。
2. 客户端配置里的 `command` 必须是绝对路径（GUI 应用不读你的 shell PATH）。
3. 改完配置重启客户端；部分客户端有"工具缓存"。

## 日志

所有内部调试信息走 stderr（MCP 模式下 stdout 只放协议报文），默认关闭：

```bash
AGENTDESK_LOG=1 agentdesk snapshot --window 设置 --include-unnamed
```
