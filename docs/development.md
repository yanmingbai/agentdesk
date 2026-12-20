# 开发指南

面向要改 agentdesk 的人。安装 / 使用见根目录 [README](../README.md)。

## 工作区结构

```
crates/agentdesk-core   能力层：env / a11y / capture / input / clipboard / store / doctor / gate / highlight
crates/agentdesk-mcp    stdio MCP 服务器（自有最小 JSON-RPC 实现，无 SDK 依赖）
crates/agentdesk-cli    CLI，命令与 MCP 工具一一对应
crates/agentdesk-gate   权限弹窗 + 高亮浮层（GTK3 + gtk-layer-shell，独立进程）
skill/SKILL.md          给智能体看的使用说明（安装器复制到客户端技能目录）
install/install.sh      安装 / 卸载
docs/                   架构、工具参考、故障排查
```

分层原则：**能力只写一份**（core），CLI 与 MCP 都只是薄壳。新增能力时先在 core 实现，再两端各接一层。

## 常用命令

```bash
cargo build                        # debug 构建
cargo test --workspace             # 单测 + MCP 握手集成测试
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # CI 同款
cargo build --release --locked
AGENTDESK_LOG=1 ./target/debug/agentdesk snapshot --window 设置
```

CI 在 `.github/workflows/ci.yml`：fmt --check → clippy -D warnings → test → release build。

## 调试技巧

- `AGENTDESK_LOG=1` 打开 stderr 调试日志（截图尺寸、D-Bus 失败原因等）。
- AT-SPI 调用超时 1.5s，失败通常静默降级为空值；先用
  `AGENTDESK_LOG=1 agentdesk windows` 看日志再改代码。
- 直接探查无障碍总线（比翻代码快）：
  ```bash
  ADDR="unix:path=$(gdbus call --session --dest org.a11y.Bus \
    --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress | sed "s/.*'\(.*\)'.*/\1/")"
  gdbus introspect --address "$ADDR" --dest :1.10 --object-path /org/a11y/atspi/accessible/root
  gdbus call --address "$ADDR" --dest :1.10 --object-path /org/a11y/atspi/accessible/2 \
    --method org.a11y.atspi.Component.GetExtents 0
  ```
  注意：`Name` 是 D-Bus **属性**（`org.freedesktop.DBus.Properties.Get`），`GetRoleName` / `GetChildren` / `GetState` / `GetExtents` 才是方法——我们踩过这个坑。

## 真机端到端验证

自动化测试只覆盖编译期与 MCP 握手；GUI 能力建议用一次性 GTK3 窗口验证（不打扰桌面）：

```python
# /tmp/e2e.py：窗口标题 "AgentDesk E2E"，含一个按钮、一个 Entry、一个计数 Label
import gi; gi.require_version('Gtk','3.0')
from gi.repository import Gtk
...  # 30 行左右的脚手架，按钮点击把 label 从 count-0 改成 count-1
```

验证清单：

1. `agentdesk windows` 能看到窗口和 bbox；
2. `agentdesk snapshot --window "AgentDesk E2E"` 按钮带 `Click` 动作；
3. `agentdesk click <id>` 后重新快照 label 变 `count-1`（走 AT-SPI，不动鼠标）;
4. `agentdesk set-text --text "中文" <entry_id>` 后快照 value 正确；
5. `agentdesk focus <entry>` + `agentdesk type --text ascii` 走 ydotool 路径；
6. `agentdesk wait --text count-1` 命中；不存在文本应超时返回 `found:false`；
7. `agentdesk shot --target "window:AgentDesk E2E"` 裁剪尺寸等于窗口 bbox。

已知限制（写入 README）：COSMIC 上 ydotool 鼠标注入基本无效，鼠标只作兜底；缩放显示器上 bbox 与截图像素可能有偏差。

## 发布流程

1. 改 `Cargo.toml` 的 `workspace.package.version` 与 `CHANGELOG.md`；
2. `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`；
3. 提交后打 tag：`git tag v0.x.y && git push origin main --tags`；
4. 观察 CI 全绿。
