# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 与语义化版本。

## [Unreleased]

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
