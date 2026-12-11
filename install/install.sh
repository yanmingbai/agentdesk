#!/usr/bin/env bash
# agentdesk 安装器：构建 CLI + MCP 服务器，安装技能文档，托管 ydotoold，并给出 MCP 注册方法。
# 用法：
#   ./install/install.sh              # 安装（幂等，可重复执行）
#   ./install/install.sh --uninstall  # 卸载本脚本装的东西（不动系统包与 MCP 配置）
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_ENTRY="${HOME}/.local/share/applications/agentdesk-settings.desktop"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
ICON_FILE="${ICON_DIR}/agentdesk.svg"
QODER_SKILL_DIR="${HOME}/.qoder-cn/skills/agentdesk"
CLAUDE_SKILL_DIR="${HOME}/.claude/skills/agentdesk"
USER_UNIT="${HOME}/.config/systemd/user/ydotoold.service"
UNIT_MARKER="# managed-by: agentdesk-install"

info()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
ok()    { printf '\033[1;32m  ✓\033[0m %s\n' "$*"; }
warn()  { printf '\033[1;33m  !\033[0m %s\n' "$*"; }
fail()  { printf '\033[1;31m  ✗\033[0m %s\n' "$*"; }

need_apt_hint() {
  warn "缺少依赖，请先安装（Debian/Ubuntu/Pop!_OS）："
  echo "      sudo apt install cosmic-utils ydotool wl-clipboard at-spi2-core libgtk-3-dev libgtk-layer-shell-dev"
}

check_deps() {
  local missing=()
  for c in cosmic-screenshot ydotool wl-copy wl-paste; do
    command -v "$c" >/dev/null 2>&1 || missing+=("$c")
  done
  if [ "${#missing[@]}" -gt 0 ]; then
    warn "缺少命令: ${missing[*]}"
    need_apt_hint
    exit 1
  fi
  command -v cargo >/dev/null 2>&1 || { fail "未找到 cargo，请先安装 Rust 工具链（https://rustup.rs）"; exit 1; }
  local pc_missing=()
  pkg-config --exists gtk+-3.0 || pc_missing+=("gtk+-3.0")
  pkg-config --exists gtk-layer-shell-0 || pc_missing+=("gtk-layer-shell-0")
  if [ "${#pc_missing[@]}" -gt 0 ]; then
    warn "缺少构建依赖（pkg-config）: ${pc_missing[*]}"
    need_apt_hint
    exit 1
  fi
  ok "依赖齐全"
}

do_uninstall() {
  info "卸载 agentdesk（仅本脚本安装的内容）"
  rm -f "$BIN_DIR/agentdesk" "$BIN_DIR/agentdesk-mcp" "$BIN_DIR/agentdesk-gate" && ok "已删除二进制"
  rm -f "$APP_ENTRY" "$ICON_FILE" && ok "已删除应用菜单入口与图标"
  rm -rf "$QODER_SKILL_DIR" && ok "已删除 Qoder 技能"
  rm -rf "$CLAUDE_SKILL_DIR" && ok "已删除 Claude 技能"
  if [ -f "$USER_UNIT" ] && grep -qF "$UNIT_MARKER" "$USER_UNIT"; then
    systemctl --user disable --now ydotoold.service >/dev/null 2>&1 || true
    rm -f "$USER_UNIT"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    ok "已停用并删除本脚本创建的 ydotoold 用户服务"
  else
    warn "未发现本脚本创建的 ydotoold 用户服务（若是别处启动的 ydotoold，保持原样）"
  fi
  echo
  echo "  系统包（ydotool 等）与 MCP 客户端里的 agentdesk 条目需要你手动删除。"
  exit 0
}

install_skill() {
  local src="$REPO_DIR/skill/SKILL.md"
  local installed=0
  if [ -d "${HOME}/.qoder-cn" ]; then
    mkdir -p "$QODER_SKILL_DIR" && cp "$src" "$QODER_SKILL_DIR/SKILL.md" && ok "技能已装到 $QODER_SKILL_DIR" && installed=1
  fi
  if [ -d "${HOME}/.claude" ]; then
    mkdir -p "$CLAUDE_SKILL_DIR" && cp "$src" "$CLAUDE_SKILL_DIR/SKILL.md" && ok "技能已装到 $CLAUDE_SKILL_DIR" && installed=1
  fi
  [ "$installed" -eq 1 ] || warn "未发现 Qoder/Claude 配置目录，跳过技能安装"
}

ensure_ydotoold() {
  if pgrep -x ydotoold >/dev/null 2>&1; then
    ok "ydotoold 已在运行"
    return
  fi
  if [ ! -w /dev/uinput ]; then
    warn "/dev/uinput 不可写，无法以用户身份启动 ydotoold。二选一："
    echo "      a) 加入 input 组后重新登录：sudo usermod -aG input $USER"
    echo "         并添加 udev 规则 /etc/udev/rules.d/60-uinput.rules："
    echo "         KERNEL==\"uinput\", GROUP=\"input\", MODE=\"0660\", OPTIONS+=\"static_node=uinput\""
    echo "      b) 以 root 启动：sudo ydotoold --socket-path=$XDG_RUNTIME_DIR/.ydotool_socket --socket-perm=0600"
    return
  fi
  mkdir -p "$(dirname "$USER_UNIT")"
  cat >"$USER_UNIT" <<EOF
$UNIT_MARKER
[Unit]
Description=ydotoold (agentdesk 键鼠注入守护)
After=graphical-session.target

[Service]
ExecStart=/usr/bin/ydotoold --socket-path=%t/.ydotool_socket --socket-perm=0600
Restart=on-failure

[Install]
WantedBy=default.target
EOF
  systemctl --user daemon-reload
  systemctl --user enable --now ydotoold.service
  ok "已创建并启动 ydotoold 用户服务（$USER_UNIT）"
}

ask_language() {
  # 首次安装询问界面语言；已有 [ui].language、AGENTDESK_LANG 或非交互安装时走默认值
  local cfg="${XDG_CONFIG_HOME:-$HOME/.config}/agentdesk/config.toml"
  if [ -n "${AGENTDESK_LANG:-}" ]; then
    ok "界面语言：$AGENTDESK_LANG（来自 AGENTDESK_LANG，跳过询问）"
    return
  fi
  if [ -f "$cfg" ] && awk '
      /^\[ui\]/ { in_ui = 1; next }
      /^\[/ { in_ui = 0 }
      in_ui && /^[[:space:]]*language[[:space:]]*=/ { found = 1 }
      END { exit !found }
    ' "$cfg"; then
    ok "界面语言已设置，跳过询问"
    return
  fi
  local lang="zh"
  if [ -t 0 ] && [ -t 1 ]; then
    echo
    info "选择界面语言 / Choose UI language"
    echo "  [1] 中文（默认）"
    echo "  [2] English"
    local choice=""
    read -r -p "请选择 / Choose [1/2]: " choice || true
    case "$choice" in
      2|2[[:space:]]*|en|EN|En|english|English) lang="en" ;;
    esac
  else
    warn "非交互安装，界面语言默认中文（可改：agentdesk config set ui.language zh|en）"
  fi
  if "$BIN_DIR/agentdesk" config set ui.language "$lang" >/dev/null 2>&1; then
    ok "界面语言：$lang"
  else
    warn "写入界面语言失败，可稍后运行：agentdesk config set ui.language zh|en"
  fi
}

print_mcp_setup() {
  echo
  info "在 MCP 客户端中注册（任选其一）"
  echo "  Qoder：设置 → MCP 服务器 → 添加，Command 填："
  echo "      $BIN_DIR/agentdesk-mcp"
  echo "  Claude Code："
  if command -v claude >/dev/null 2>&1; then
    echo "      claude mcp add --scope user agentdesk -- $BIN_DIR/agentdesk-mcp"
  else
    echo "      claude mcp add --scope user agentdesk -- $BIN_DIR/agentdesk-mcp"
    echo "      （未检测到 claude 命令，可稍后再执行）"
  fi
  echo "  其它 stdio 客户端（通用 JSON）："
  cat <<EOF
      {"mcpServers":{"agentdesk":{"command":"$BIN_DIR/agentdesk-mcp","args":[]}}}
EOF
}

main() {
  case "${1:-}" in
    --uninstall) do_uninstall ;;
    --help|-h) sed -n '2,6p' "$0"; exit 0 ;;
  esac

  info "agentdesk 安装"
  check_deps

  info "构建 release 二进制（首次编译需要几分钟）"
  (cd "$REPO_DIR" && cargo build --release --locked)
  ok "构建完成"

  mkdir -p "$BIN_DIR"
  install -m755 "$REPO_DIR/target/release/agentdesk" "$BIN_DIR/agentdesk"
  install -m755 "$REPO_DIR/target/release/agentdesk-mcp" "$BIN_DIR/agentdesk-mcp"
  install -m755 "$REPO_DIR/target/release/agentdesk-gate" "$BIN_DIR/agentdesk-gate"
  ok "二进制已装到 $BIN_DIR"
  # 应用菜单入口 + 专属矢量图标：无请求时打开权限门设置窗口
  mkdir -p "$(dirname "$APP_ENTRY")" "$ICON_DIR"
  install -m644 "$REPO_DIR/assets/agentdesk.svg" "$ICON_FILE"
  cat > "$APP_ENTRY" <<DESKTOP
[Desktop Entry]
Type=Application
Name=agentdesk 设置
Comment=输入权限门：默认动作与等待时间
Exec=${BIN_DIR}/agentdesk config ui
Terminal=false
Icon=agentdesk
Categories=Settings;
DESKTOP
  update-desktop-database "$(dirname "$APP_ENTRY")" >/dev/null 2>&1 || true
  ok "应用菜单入口与图标已装（$APP_ENTRY）"

  if ! ldconfig -p 2>/dev/null | grep -q 'libgtk-layer-shell'; then
    warn "运行时缺少 libgtk-layer-shell0，输入权限门会降级为普通窗口；建议：sudo apt install libgtk-layer-shell0"
  fi

  case ":$PATH:" in
    *":$BIN_DIR:"*) ok "PATH 已包含 $BIN_DIR" ;;
    *) warn "$BIN_DIR 不在 PATH 中，请把 \`export PATH=\"\$HOME/.local/bin:\$PATH\"\` 加入 shell 配置" ;;
  esac

  install_skill
  ensure_ydotoold
  ask_language
  print_mcp_setup

  echo
  info "自检"
  if "$BIN_DIR/agentdesk" doctor --fix --pretty; then
    ok "doctor 通过，安装完成"
  else
    warn "doctor 未全绿，按上面提示处理后重跑：$BIN_DIR/agentdesk doctor --fix"
  fi
}

main "$@"
