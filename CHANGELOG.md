# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 与语义化版本。

## [Unreleased]

### 新增

- 输入法切换工具 `ime`（MCP 工具与 CLI `agentdesk ime`）：走 `fcitx5-remote`（DBus）查询状态与中英文切换，不注入键盘、不弹权限门、结果可查；`action=status`（返回 `available/state/im/keyboard_layout`，状态数不能判断中英文，看 `im`/`keyboard_layout`）、`en`（切到当前组键盘布局）、`zh`（切到当前组内首个中文输入法）、`toggle`（等同 `fcitx5-remote -t`，多输入法组里不保证是英文）、`set`（按名字切，`name` 如 `keyboard-us`/`pinyin`/`wowtype`）；键盘布局名与中文输入法名从 `~/.config/fcitx5/profile` 当前组解析；切换类动作受全局急停约束，`status` 不受限。实测：COSMIC + GTK fcitx 模块下注入 `ctrl+space` 会被 fcitx5 消费但不切换状态，故不用按键注入方案
- 观测绑定校验：`ui_click` / `ui_focus` / `ui_set_text`（CLI `click` / `focus` / `set-text`）执行前读取目标节点当前的名称与角色，与快照记录不一致或节点已不可访问时拒绝并提示重新 `ui_snapshot`；元素名称本身动态变化时可传 `force: true` / `--force` 跳过
- 输入预演（dry-run）：`key` / `type_text` / `mouse` 支持 `dry_run: true`（CLI `--dry-run`），只做参数校验并返回执行计划（将发送的按键与 uinput 序列 / 输入模式与字符数 / 鼠标动作、目标窗口、是否处于急停），不注入事件、不弹权限门、不改剪贴板
- 全局急停开关：`agentdesk gate stop` / `agentdesk gate resume`（标志文件 `~/.cache/agentdesk/input-stopped`，`AGENTDESK_STOP_FLAG` 可覆盖；实现位于 core 的 `gate` 模块，CLI 仅暴露运维入口）；生效期间 fail-closed 拒绝一切输入注入与无障碍 UI 动作并给出中英文提示；MCP 工具 `session_stop` / `session_resume`；权限窗新增「拒绝并停止 / Reject & Stop」按钮（拒绝当前请求并写入停止标志），倒计时期间检测到外部急停（如 CLI `gate stop`）时自动按拒绝退出
- 屏幕高亮标注 `highlight`：MCP 工具与 CLI `agentdesk highlight`，由 `agentdesk-gate --highlight` 以 GTK3 + wlr-layer-shell 全屏透明覆盖层绘制圆角矩形框与文字标签（橙色描边，位于框所在显示器，按显示器缩放换算物理像素），默认 2.5 秒后自动消失（`duration_ms` 500–60000），不抢键盘焦点、鼠标穿透，无需输入权限门；支持 `bbox`（逻辑坐标，与 `ui_snapshot` / `windows` 一致）或 `element_id`（实时读取坐标并做观测绑定校验，标签缺省为元素名）；`screenshot` / `shot` 截图时自动隐藏标注、截完恢复（`~/.cache/agentdesk/highlights/<pid>.pid` 登记 + SIGUSR1/SIGUSR2，校验目标进程命令行防误伤）
- 权限门「同意后免询问」：权限窗点一次「接受」后，在免询问时长内（`trust_enabled` 默认开启、`trust_secs` 默认 300 秒即 5 分钟）新的键鼠输入请求直接放行、不再弹窗（标志文件 `~/.cache/agentdesk/gate-trust`，`AGENTDESK_TRUST_FLAG` 可覆盖）；超时自动同意不算用户同意；弹窗底部提示「接受后 N 分钟内不再询问」；设置面板新增「同意后免询问」开关（开启/关闭）与时长调节（1 分钟步进，1–60 分钟），`agentdesk config set gate.trust_enabled|gate.trust_secs` 亦可；`agentdesk config get` 增加 `trust` 字段（是否生效与剩余秒数）；`agentdesk gate stop` 立即作废已有免询问窗口；排队中的请求拿到锁后会重新检查免询问窗口
- 权限门弹层/浮层显示的目标窗口改为经 `focused_window` 单次查询（抽取为 `a11y::focused_window`，dry-run 与权限门共用）

### 文档

- 更新 README / README.en / `docs/tools.md` / `docs/architecture.md` / `docs/troubleshooting.md` / `skill/SKILL.md`：工具数 12 → 15，补充 `highlight`、全局急停、观测绑定校验与 dry-run 说明
- 更新 README / README.en / `docs/tools.md` / `docs/architecture.md` / `docs/troubleshooting.md` / `docs/workflow-timing.md` / `skill/SKILL.md`：工具数 15 → 16，补充 `ime` 输入法切换说明与 `type_text` 按状态规避输入法的新行为

### 修复

- `type_text` 按键路径的输入法规避从「`fcitx5-remote -n` 输出包含 `pinyin` 才算」改为按状态判断：当前输入法名不是 `keyboard-*` 布局（如 `wowtype`/`pinyin`）即临时切到当前组键盘布局，输完按**原输入法名**还原（不再硬编码 `pinyin`，也不再漏掉 `wowtype` 等其他中文引擎）；已是键盘布局时不做任何切换
- `highlight` 用 `element_id` 定位时，对 Chromium/Electron 系应用（AT-SPI 工具包名为 `Chromium`，如 Qoder、Chrome）在缩放显示器上上报的物理像素坐标自动除以缩放比换算回逻辑坐标（仅在所有启用显示器缩放一致时），修复 150% 缩放下高亮框偏移 ×1.5 的问题
- `highlight` 拉起浮层的子进程 stdout 重定向到 null，避免占用 CLI/MCP 调用方的 stdout 管道导致调用方等待标注结束才收到 EOF

## [0.2.0] - 2026-12-12

### 新增

- 输入权限门：`key` / `type_text` / `mouse` 执行前弹出确认窗（接受 / 拒绝 / 等待）。等待时收起为屏幕顶部可拖动的置顶浮窗（wlr-layer-shell，不抢键盘焦点），超时未操作按配置默认动作执行
- 权限窗左上角设置按钮：直接修改超时默认动作（同意/拒绝）与等待时间（5s 步进），改动即时保存到 config.toml 并对当前倒计时重新计时
- 界面多语言（中文 / English）：权限窗与设置窗全部文案双语化；设置面板内「语言」下拉框切换即时生效并存盘；`agentdesk config set ui.language zh|en`；`AGENTDESK_LANG` 环境变量可临时覆盖；安装器首次安装时询问语言（非交互安装默认中文）
- 空闲设置入口：`agentdesk config ui` 随时打开独立设置窗（无请求、无倒计时）；安装器附带应用菜单「agentdesk 设置」入口，配专属矢量图标（盾牌+光标，`assets/agentdesk.svg`）
- `agentdesk-gate` 二进制（GTK3 + gtk-layer-shell；不支持 layer-shell 时自动降级为普通窗口；矢量 SVG 齿轮图标）
- 配置 `~/.config/agentdesk/config.toml`（`[gate]` enabled / timeout_secs / default_action，`[ui]` language）与 `agentdesk config get|set` 子命令；`AGENTDESK_GATE=0` 可临时关闭
- doctor 增加「输入权限门」检查；多个并发请求串行排队，一次只弹一个窗

### 文档

- README 中英双语改版：徽章、产品截图（权限弹窗 / 设置面板，中英各一套）、亮点速览、架构图、兼容性说明；补充 MIT LICENSE 文件

## [0.1.0] - 2026-12-12

首个版本，面向 Pop!_OS / COSMIC (Wayland)。

### 新增

- `agentdesk` CLI 与 `agentdesk-mcp`（stdio MCP 服务器，12 个工具）：
  - 屏幕：`screenshot`（整屏 / 指定显示器 / 窗口 / 像素裁剪，JPEG/PNG，等比缩放）
  - 无障碍：`windows`、`ui_snapshot`（落盘快照 + element id）、`ui_click`、`ui_focus`、`ui_set_text`、`wait_for`
  - 输入：`key`（组合键）、`type_text`（ASCII 走注入、中文走剪贴板粘贴并还原）、`mouse`（兜底）
  - 其它：`clipboard`（读写）、`doctor`（环境自检 + `--fix` 启用无障碍）
- AT-SPI2 直连实现：应用/窗口枚举、UI 树遍历、动作、聚焦、写文本、等待文本或窗口出现
- ydotool 键盘注入（fcitx5 输入法自动规避与还原）
- cosmic-screenshot 免交互截图 + 多显示器坐标拼接
- 快照持久化（10 分钟 TTL、最多 40 份，原子写入）
- 智能体技能文档 `skill/SKILL.md`（触发条件写明"看屏幕 / 点按钮 / 输文字优先用它"）
- `install/install.sh`：构建安装、技能复制（Qoder / Claude）、ydotoold 用户服务托管、`--uninstall`
- 文档：中文 README（主）+ 英文 README，架构 / 工具 / 故障排查 / 开发指南
- CI：fmt、clippy `-D warnings`、test、release build

### 已知限制

- COSMIC 下 ydotool 鼠标注入基本无效，坐标点击仅作兜底，首选 `ui_click`
- 缩放显示器（scale ≠ 1）上无障碍 bbox 与截图像素可能有偏差
- 双屏逻辑坐标重叠时，整屏拼接图的相应区域被后绘制的屏覆盖
- 依赖应用自身暴露 AT-SPI 树，Electron 应用可能需要 `--force-renderer-accessibility`

[Unreleased]: https://github.com/yanmingbai/agentdesk/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/yanmingbai/agentdesk/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/yanmingbai/agentdesk/releases/tag/v0.1.0
