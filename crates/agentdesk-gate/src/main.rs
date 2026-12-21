//! agentdesk-gate：键鼠注入前的权限确认小窗。
//!
//! 由 agentdesk-core 的权限门拉起，等待用户选择，以退出码回传决定：
//! 0 = 接受，2 = 拒绝，3 = 异常（调用方按拒绝处理）。
//!
//! Wayland 下用 wlr-layer-shell 固定在屏幕顶部置顶显示，且不抢键盘焦点；
//! 不可用时降级为普通窗口（置顶尽力而为）。整个卡片可拖动。

// GTK 的可用信号有多个参数，统一用无类型闭包避免逐个标注
#![allow(clippy::type_complexity)]

use agentdesk_core::gate::{self, DefaultAction, GateSettings, Language};
use clap::Parser;
use gtk::glib::Propagation;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell, is_supported};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "agentdesk-gate",
    version,
    about = "agentdesk 输入权限确认窗（内部使用）"
)]
struct Args {
    /// 请求说明（展示给用户，不含敏感内容）；--settings 模式下可省略
    #[arg(long)]
    action: Option<String>,
    /// 附加信息，如目标窗口标题
    #[arg(long, default_value = "")]
    detail: String,
    /// 超时秒数；超时未操作则按默认动作执行
    #[arg(long, default_value_t = 15)]
    timeout_secs: u64,
    /// 超时默认动作
    #[arg(long, value_parser = ["accept", "reject"], default_value = "reject")]
    default: String,
    /// 仅打开设置窗口（空闲时调整参数，无请求、无倒计时）
    #[arg(long)]
    settings: bool,
    /// 屏幕高亮标注模式（内部使用）：透明浮层画矩形框+文字，自动消失
    #[arg(long)]
    highlight: bool,
    /// 高亮矩形（逻辑屏幕坐标，与 ui_snapshot/windows 的 bbox 一致）
    #[arg(long, allow_hyphen_values = true)]
    x: Option<i32>,
    #[arg(long, allow_hyphen_values = true)]
    y: Option<i32>,
    #[arg(long)]
    width: Option<u32>,
    #[arg(long)]
    height: Option<u32>,
    /// 高亮标签文字
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    text: String,
    /// 高亮自动消失时长（毫秒）
    #[arg(long, default_value_t = 2500)]
    duration_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Accept,
    Reject,
}

impl Decision {
    fn exit_code(self) -> i32 {
        match self {
            Decision::Accept => 0,
            Decision::Reject => 2,
        }
    }
}

const CSS: &str = r#"
#gate-card {
    background-color: rgba(18, 19, 24, 0.97);
    border-radius: 14px;
    border: 1px solid rgba(255, 255, 255, 0.12);
}
.gate-title { color: #cfd3dc; font-size: 12px; font-weight: 600; }
.gate-count { color: #ffb86b; font-size: 12px; }
.gate-action { color: #f2f3f7; font-size: 15px; font-weight: 600; }
.gate-detail { color: #8b90a0; font-size: 11px; }
button.gate-btn {
    border-radius: 8px;
    padding: 6px 16px;
    background-image: none;
    box-shadow: none;
    border: none;
    color: #ffffff;
}
button.gate-btn.accept { background-color: #2ea043; }
button.gate-btn.accept:hover { background-color: #3fb950; }
button.gate-btn.reject { background-color: #c93c37; }
button.gate-btn.reject:hover { background-color: #e5534b; }
button.gate-btn.wait { background-color: #3d3d46; }
button.gate-btn.wait:hover { background-color: #4a4a55; }
button.gate-btn.stop { background-color: #9a6700; }
button.gate-btn.stop:hover { background-color: #b47e00; }
button.gate-gear {
    background: none;
    background-image: none;
    border: none;
    box-shadow: none;
    padding: 0 4px;
    color: #8b90a0;
    font-size: 14px;
}
button.gate-gear:hover { color: #cfd3dc; }
.gate-settings { border-top: 1px solid rgba(255, 255, 255, 0.08); padding-top: 8px; }
.gate-setting-label { color: #cfd3dc; font-size: 12px; }
.gate-setting-value { color: #ffb86b; font-size: 12px; font-weight: 600; }
button.gate-chip {
    background-image: none;
    box-shadow: none;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 1px 10px;
    background-color: #2a2b33;
    color: #8b90a0;
    font-size: 11px;
}
button.gate-chip:hover { color: #cfd3dc; }
button.gate-chip.active-accept { background-color: #2ea043; border-color: #2ea043; color: #ffffff; }
button.gate-chip.active-reject { background-color: #c93c37; border-color: #c93c37; color: #ffffff; }
button.gate-chip.active-off { background-color: #3d3d46; border-color: #4a4a55; color: #ffffff; }
button.gate-step {
    background-image: none;
    box-shadow: none;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 0 9px;
    background-color: #2a2b33;
    color: #cfd3dc;
    font-size: 11px;
}
button.gate-step:hover { background-color: #3d3d46; }
combobox.gate-lang button {
    background-image: none;
    box-shadow: none;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 0 8px;
    background-color: #2a2b33;
    color: #cfd3dc;
    font-size: 11px;
}
combobox.gate-lang button:hover { background-color: #3d3d46; }
window.hl-window { background-color: transparent; }
.hl-label {
    background-color: rgba(18, 19, 24, 0.96);
    color: #f2f3f7;
    border: 1px solid rgba(255, 184, 107, 0.85);
    border-radius: 8px;
    padding: 5px 10px;
    font-size: 12px;
    font-weight: 600;
}
"#;

fn install_css() {
    let provider = gtk::CssProvider::new();
    if provider.load_from_data(CSS.as_bytes()).is_err() {
        eprintln!("agentdesk-gate: CSS 加载失败（继续使用默认样式）");
    }
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn monitor_under_pointer() -> Option<gtk::gdk::Monitor> {
    let display = gtk::gdk::Display::default()?;
    let by_pointer = display
        .default_seat()
        .and_then(|seat| seat.pointer())
        .map(|pointer| {
            let (_, x, y) = pointer.position();
            (x, y)
        })
        .and_then(|(x, y)| display.monitor_at_point(x, y));
    by_pointer
        .or_else(|| display.primary_monitor())
        .or_else(|| display.monitor(0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Zh,
    En,
}

impl Lang {
    fn core(self) -> Language {
        match self {
            Lang::Zh => Language::Zh,
            Lang::En => Language::En,
        }
    }

    fn from_core(l: Language) -> Self {
        match l {
            Language::Zh => Lang::Zh,
            Language::En => Lang::En,
        }
    }
}

struct Texts {
    request_title: &'static str,
    waiting_title: &'static str,
    settings_title: &'static str,
    btn_accept: &'static str,
    btn_reject: &'static str,
    btn_reject_stop: &'static str,
    btn_wait: &'static str,
    btn_done: &'static str,
    stop_tooltip: &'static str,
    word_accept: &'static str,
    word_reject: &'static str,
    default_action_label: &'static str,
    wait_time_label: &'static str,
    trust_label: &'static str,
    trust_time_label: &'static str,
    word_on: &'static str,
    word_off: &'static str,
    language_label: &'static str,
    hint_initial: &'static str,
    hint_saved: &'static str,
    hint_error_prefix: &'static str,
    gear_tooltip: &'static str,
}

const TEXTS_ZH: Texts = Texts {
    request_title: "agentdesk 请求输入权限",
    waiting_title: "agentdesk · 等待中",
    settings_title: "agentdesk 设置",
    btn_accept: "接受",
    btn_reject: "拒绝",
    btn_reject_stop: "拒绝并停止",
    btn_wait: "等待",
    btn_done: "完成",
    stop_tooltip: "拒绝本次输入并开启全局急停：暂停一切自动化输入，直到运行 agentdesk gate resume",
    word_accept: "同意",
    word_reject: "拒绝",
    default_action_label: "超时默认动作",
    wait_time_label: "超时等待",
    trust_label: "同意后免询问",
    trust_time_label: "免询问时长",
    word_on: "开启",
    word_off: "关闭",
    language_label: "语言",
    hint_initial: "改动立即保存到 config.toml",
    hint_saved: "已保存，立即生效",
    hint_error_prefix: "保存失败：",
    gear_tooltip: "修改默认动作与等待时间",
};

const TEXTS_EN: Texts = Texts {
    request_title: "agentdesk input permission",
    waiting_title: "agentdesk · waiting",
    settings_title: "agentdesk settings",
    btn_accept: "Accept",
    btn_reject: "Reject",
    btn_reject_stop: "Reject & Stop",
    btn_wait: "Wait",
    btn_done: "Done",
    stop_tooltip: "Reject this request and turn on the global emergency stop: pause all automation input until `agentdesk gate resume`",
    word_accept: "accept",
    word_reject: "reject",
    default_action_label: "Default on timeout",
    wait_time_label: "Timeout",
    trust_label: "Skip prompts after accept",
    trust_time_label: "Skip duration",
    word_on: "On",
    word_off: "Off",
    language_label: "Language",
    hint_initial: "Changes save to config.toml immediately",
    hint_saved: "Saved, applied immediately",
    hint_error_prefix: "Save failed: ",
    gear_tooltip: "Change default action and timeout",
};

fn texts(l: Lang) -> &'static Texts {
    match l {
        Lang::Zh => &TEXTS_ZH,
        Lang::En => &TEXTS_EN,
    }
}

fn countdown_text(l: Lang, remaining: Duration, default: Decision) -> String {
    let word = match (l, default) {
        (Lang::Zh, Decision::Accept) => TEXTS_ZH.word_accept,
        (Lang::Zh, Decision::Reject) => TEXTS_ZH.word_reject,
        (Lang::En, Decision::Accept) => TEXTS_EN.word_accept,
        (Lang::En, Decision::Reject) => TEXTS_EN.word_reject,
    };
    match l {
        Lang::Zh => format!("剩余 {}s · 超时自动{}", remaining.as_secs(), word),
        Lang::En => format!("{}s left · auto-{} on timeout", remaining.as_secs(), word),
    }
}

fn seconds_text(l: Lang, secs: u64) -> String {
    match l {
        Lang::Zh => format!("{secs} 秒"),
        Lang::En => format!("{secs} s"),
    }
}

/// 整分钟显示为分钟，否则回退秒（CLI 可设置任意秒数）。
fn duration_text(l: Lang, secs: u64) -> String {
    if secs >= 60 && secs % 60 == 0 {
        let mins = secs / 60;
        match l {
            Lang::Zh => format!("{mins} 分钟"),
            Lang::En => format!("{mins} min"),
        }
    } else {
        seconds_text(l, secs)
    }
}

fn trust_note_text(l: Lang, secs: u64) -> String {
    let d = duration_text(l, secs);
    match l {
        Lang::Zh => format!("接受后 {d}内不再询问"),
        Lang::En => format!("After Accept, no prompts for the next {d}"),
    }
}

/// 矢量齿轮图标（内嵌 SVG，按颜色与尺寸渲染；无 SVG 加载器时返回 None 走字形兜底）
const GEAR_SVG: &str = include_str!("../assets/gear.svg");

fn gear_pixbuf(color: &str) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let svg = GEAR_SVG.replace("__COLOR__", color);
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.set_size(16, 16);
    loader.write(svg.as_bytes()).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

fn set_gear_color(btn: &gtk::Button, color: &str) {
    if let Some(pixbuf) = gear_pixbuf(color)
        && let Some(image) = btn.child().and_downcast::<gtk::Image>()
    {
        image.set_from_pixbuf(Some(&pixbuf));
    }
}

fn refresh_chips(accept: &gtk::Button, reject: &gtk::Button, d: Decision) {
    for b in [accept, reject] {
        b.style_context().remove_class("active-accept");
        b.style_context().remove_class("active-reject");
    }
    match d {
        Decision::Accept => accept.style_context().add_class("active-accept"),
        Decision::Reject => reject.style_context().add_class("active-reject"),
    }
}

fn refresh_trust_chips(on: &gtk::Button, off: &gtk::Button, enabled: bool) {
    on.style_context().remove_class("active-accept");
    off.style_context().remove_class("active-off");
    if enabled {
        on.style_context().add_class("active-accept");
    } else {
        off.style_context().add_class("active-off");
    }
}

fn main() {
    let args = Args::parse();
    if args.highlight {
        highlight_main(&args);
    }
    let settings_only = args.settings;
    if !settings_only && args.action.is_none() {
        eprintln!("agentdesk-gate: 缺少 --action（空闲时调整参数请用 --settings）");
        std::process::exit(3);
    }
    let lang: Rc<Cell<Lang>> = Rc::new(Cell::new(Lang::from_core(gate::load_language())));
    let l0 = lang.get();
    let default0 = match args.default.as_str() {
        "accept" => Decision::Accept,
        _ => Decision::Reject,
    };
    let default: Rc<Cell<Decision>> = Rc::new(Cell::new(default0));
    let timeout0 = args.timeout_secs.max(1);
    // 设置面板改的就是真实的配置文件内容（保留其它小节）
    let settings: Rc<RefCell<GateSettings>> = Rc::new(RefCell::new({
        let mut s = gate::load_settings();
        s.timeout_secs = timeout0;
        s.default_action = match default0 {
            Decision::Accept => DefaultAction::Accept,
            Decision::Reject => DefaultAction::Reject,
        };
        s
    }));
    let trust0_enabled = settings.borrow().trust_enabled;
    let trust0_secs = settings.borrow().trust_secs;
    let deadline: Rc<Cell<Instant>> =
        Rc::new(Cell::new(Instant::now() + Duration::from_secs(timeout0)));
    if gtk::init().is_err() {
        eprintln!("agentdesk-gate: GTK 初始化失败（没有可用的图形会话？）");
        std::process::exit(3);
    }
    install_css();

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("agentdesk");
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.set_app_paintable(true);
    if let Some(screen) = gtk::gdk::Screen::default() {
        window.set_visual(screen.rgba_visual().as_ref());
    }

    let monitor = monitor_under_pointer();
    let (mon_w, mon_h) = monitor
        .as_ref()
        .map(|m| {
            let g = m.geometry();
            (g.width(), g.height())
        })
        .unwrap_or((1920, 1080));

    let layered = is_supported();
    if layered {
        window.init_layer_shell();
        window.set_namespace("agentdesk-gate");
        window.set_layer(Layer::Top);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_layer_shell_margin(Edge::Top, 10);
        window.set_keyboard_mode(KeyboardMode::None);
        if let Some(m) = monitor.as_ref() {
            window.set_monitor(m);
        }
    } else {
        eprintln!("agentdesk-gate: 不支持 layer-shell，降级为普通窗口（置顶不保证）");
        window.set_keep_above(true);
        window.set_position(gtk::WindowPosition::Center);
    }

    // ---- UI ----
    let card = gtk::EventBox::new();
    card.set_visible_window(true);
    card.set_above_child(false);
    card.set_widget_name("gate-card");
    card.add_events(
        gtk::gdk::EventMask::BUTTON_PRESS_MASK
            | gtk::gdk::EventMask::BUTTON_RELEASE_MASK
            | gtk::gdk::EventMask::POINTER_MOTION_MASK,
    );

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 10);
    outer.set_border_width(14);
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let gear_btn = gtk::Button::new();
    if let Some(pixbuf) = gear_pixbuf("#8b90a0") {
        gear_btn.add(&gtk::Image::from_pixbuf(Some(&pixbuf)));
        gear_btn.connect_enter_notify_event(|btn, _| {
            set_gear_color(btn, "#cfd3dc");
            Propagation::Proceed
        });
        gear_btn.connect_leave_notify_event(|btn, _| {
            set_gear_color(btn, "#8b90a0");
            Propagation::Proceed
        });
    } else {
        gear_btn.set_label("⚙");
    }
    gear_btn.set_relief(gtk::ReliefStyle::None);
    gear_btn.style_context().add_class("gate-gear");
    gear_btn.set_tooltip_text(Some(texts(l0).gear_tooltip));
    gear_btn.set_focus_on_click(false);
    let title = gtk::Label::new(Some(if settings_only {
        texts(l0).settings_title
    } else {
        texts(l0).request_title
    }));
    title.style_context().add_class("gate-title");
    title.set_xalign(0.0);
    let count = gtk::Label::new(Some(&countdown_text(
        l0,
        Duration::from_secs(timeout0),
        default0,
    )));
    count.style_context().add_class("gate-count");
    count.set_xalign(1.0);
    title_row.pack_start(&gear_btn, false, false, 0);
    title_row.pack_start(&title, true, true, 0);
    title_row.pack_end(&count, false, false, 0);
    if settings_only {
        gear_btn.hide();
        count.hide();
    }

    let action_label = gtk::Label::new(Some(args.action.as_deref().unwrap_or("")));
    action_label.style_context().add_class("gate-action");
    action_label.set_xalign(0.0);
    action_label.set_line_wrap(true);
    action_label.set_max_width_chars(48);
    if settings_only {
        action_label.hide();
    }

    let detail_label = gtk::Label::new(Some(&args.detail));
    detail_label.style_context().add_class("gate-detail");
    detail_label.set_xalign(0.0);
    detail_label.set_line_wrap(true);
    detail_label.set_max_width_chars(52);
    if args.detail.is_empty() {
        detail_label.hide();
    }

    // ---- 设置面板（齿轮展开，改动即时保存） ----
    let settings_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    settings_box.style_context().add_class("gate-settings");

    let def_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let def_label = gtk::Label::new(Some(texts(l0).default_action_label));
    def_label.style_context().add_class("gate-setting-label");
    let accept_chip = gtk::Button::with_label(texts(l0).word_accept);
    let reject_chip = gtk::Button::with_label(texts(l0).word_reject);
    for c in [&accept_chip, &reject_chip] {
        c.set_relief(gtk::ReliefStyle::None);
        c.set_focus_on_click(false);
        c.style_context().add_class("gate-chip");
    }
    def_row.pack_start(&def_label, false, false, 0);
    def_row.pack_start(&accept_chip, false, false, 0);
    def_row.pack_start(&reject_chip, false, false, 0);

    let time_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let time_label = gtk::Label::new(Some(texts(l0).wait_time_label));
    time_label.style_context().add_class("gate-setting-label");
    let minus_btn = gtk::Button::with_label("−");
    let plus_btn = gtk::Button::with_label("+");
    for b in [&minus_btn, &plus_btn] {
        b.set_relief(gtk::ReliefStyle::None);
        b.set_focus_on_click(false);
        b.style_context().add_class("gate-step");
    }
    let time_value = gtk::Label::new(Some(&seconds_text(l0, timeout0)));
    time_value.style_context().add_class("gate-setting-value");
    time_row.pack_start(&time_label, false, false, 0);
    time_row.pack_start(&minus_btn, false, false, 0);
    time_row.pack_start(&time_value, false, false, 0);
    time_row.pack_start(&plus_btn, false, false, 0);

    let trust_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let trust_label = gtk::Label::new(Some(texts(l0).trust_label));
    trust_label.style_context().add_class("gate-setting-label");
    let trust_on_chip = gtk::Button::with_label(texts(l0).word_on);
    let trust_off_chip = gtk::Button::with_label(texts(l0).word_off);
    for c in [&trust_on_chip, &trust_off_chip] {
        c.set_relief(gtk::ReliefStyle::None);
        c.set_focus_on_click(false);
        c.style_context().add_class("gate-chip");
    }
    trust_row.pack_start(&trust_label, false, false, 0);
    trust_row.pack_start(&trust_on_chip, false, false, 0);
    trust_row.pack_start(&trust_off_chip, false, false, 0);

    let trust_time_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let trust_time_label = gtk::Label::new(Some(texts(l0).trust_time_label));
    trust_time_label
        .style_context()
        .add_class("gate-setting-label");
    let trust_minus_btn = gtk::Button::with_label("−");
    let trust_plus_btn = gtk::Button::with_label("+");
    for b in [&trust_minus_btn, &trust_plus_btn] {
        b.set_relief(gtk::ReliefStyle::None);
        b.set_focus_on_click(false);
        b.style_context().add_class("gate-step");
    }
    let trust_time_value = gtk::Label::new(Some(&duration_text(l0, trust0_secs)));
    trust_time_value
        .style_context()
        .add_class("gate-setting-value");
    trust_time_row.pack_start(&trust_time_label, false, false, 0);
    trust_time_row.pack_start(&trust_minus_btn, false, false, 0);
    trust_time_row.pack_start(&trust_time_value, false, false, 0);
    trust_time_row.pack_start(&trust_plus_btn, false, false, 0);
    trust_time_row.set_sensitive(trust0_enabled);

    let lang_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let lang_label = gtk::Label::new(Some(texts(l0).language_label));
    lang_label.style_context().add_class("gate-setting-label");
    let lang_combo = gtk::ComboBoxText::new();
    lang_combo.append_text("中文");
    lang_combo.append_text("English");
    lang_combo.set_active(Some(match l0 {
        Lang::Zh => 0,
        Lang::En => 1,
    }));
    lang_combo.style_context().add_class("gate-lang");
    lang_row.pack_start(&lang_label, false, false, 0);
    lang_row.pack_start(&lang_combo, false, false, 0);

    let settings_hint = gtk::Label::new(Some(texts(l0).hint_initial));
    settings_hint.style_context().add_class("gate-detail");
    settings_hint.set_xalign(0.0);

    settings_box.pack_start(&def_row, false, false, 0);
    settings_box.pack_start(&time_row, false, false, 0);
    settings_box.pack_start(&trust_row, false, false, 0);
    settings_box.pack_start(&trust_time_row, false, false, 0);
    settings_box.pack_start(&lang_row, false, false, 0);
    settings_box.pack_start(&settings_hint, false, false, 0);
    refresh_chips(&accept_chip, &reject_chip, default0);
    refresh_trust_chips(&trust_on_chip, &trust_off_chip, trust0_enabled);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let accept_btn = gtk::Button::with_label(texts(l0).btn_accept);
    let reject_btn = gtk::Button::with_label(texts(l0).btn_reject);
    let stop_btn = gtk::Button::with_label(texts(l0).btn_reject_stop);
    let wait_btn = gtk::Button::with_label(texts(l0).btn_wait);
    for (b, cls) in [
        (&accept_btn, "accept"),
        (&reject_btn, "reject"),
        (&stop_btn, "stop"),
        (&wait_btn, "wait"),
    ] {
        b.style_context().add_class("gate-btn");
        b.style_context().add_class(cls);
    }
    stop_btn.set_tooltip_text(Some(texts(l0).stop_tooltip));
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    buttons.pack_start(&spacer, true, true, 0);
    let done_btn_opt = if settings_only {
        let done_btn = gtk::Button::with_label(texts(l0).btn_done);
        done_btn.style_context().add_class("gate-btn");
        done_btn.style_context().add_class("accept");
        let window_d = window.clone();
        done_btn.connect_clicked(move |_| window_d.close());
        buttons.pack_end(&done_btn, false, false, 0);
        Some(done_btn)
    } else {
        buttons.pack_end(&reject_btn, false, false, 0);
        buttons.pack_end(&accept_btn, false, false, 0);
        buttons.pack_end(&wait_btn, false, false, 0);
        buttons.pack_start(&stop_btn, false, false, 0);
        None
    };

    let trust_note = gtk::Label::new(Some(&trust_note_text(l0, trust0_secs)));
    trust_note.style_context().add_class("gate-detail");
    trust_note.set_xalign(0.0);
    trust_note.set_line_wrap(true);
    trust_note.set_max_width_chars(52);

    outer.pack_start(&title_row, false, false, 0);
    outer.pack_start(&action_label, false, false, 0);
    outer.pack_start(&detail_label, false, false, 0);
    outer.pack_start(&settings_box, false, false, 0);
    outer.pack_start(&buttons, false, false, 0);
    outer.pack_start(&trust_note, false, false, 0);
    card.add(&outer);
    window.add(&card);

    let decision: Rc<Cell<Option<Decision>>> = Rc::new(Cell::new(None));

    // ---- 拖动（layer-shell 靠动态 margin 实现） ----
    let cur_left = Rc::new(Cell::new(0i32));
    let cur_top = Rc::new(Cell::new(10i32));
    let dragged = Rc::new(Cell::new(false));
    let centered = Rc::new(Cell::new(false));

    if layered {
        let window_c = window.clone();
        let cur_left_c = cur_left.clone();
        let dragged_c = dragged.clone();
        let centered_c = centered.clone();
        window.connect_size_allocate(move |_, alloc| {
            if dragged_c.get() || centered_c.get() {
                return;
            }
            let left = ((mon_w - alloc.width()) / 2).max(0);
            cur_left_c.set(left);
            window_c.set_layer_shell_margin(Edge::Left, left);
            centered_c.set(true);
        });
    }

    struct DragState {
        active: bool,
        press_x: f64,
        press_y: f64,
    }
    let drag = Rc::new(RefCell::new(DragState {
        active: false,
        press_x: 0.0,
        press_y: 0.0,
    }));

    if layered {
        let drag_c = drag.clone();
        card.connect_button_press_event(move |_, ev| {
            if ev.button() == 1 {
                let mut d = drag_c.borrow_mut();
                d.active = true;
                let (x, y) = ev.position();
                d.press_x = x;
                d.press_y = y;
            }
            Propagation::Proceed
        });

        let drag_m = drag.clone();
        let dragged_m = dragged.clone();
        let cur_left_m = cur_left.clone();
        let cur_top_m = cur_top.clone();
        let window_m = window.clone();
        card.connect_motion_notify_event(move |_, ev| {
            let d = drag_m.borrow();
            if !d.active {
                return Propagation::Proceed;
            }
            dragged_m.set(true);
            let (x, y) = ev.position();
            let mut left = cur_left_m.get() + (x - d.press_x) as i32;
            let mut top = cur_top_m.get() + (y - d.press_y) as i32;
            left = left.clamp(0, (mon_w - 200).max(0));
            top = top.clamp(0, (mon_h - 80).max(0));
            cur_left_m.set(left);
            cur_top_m.set(top);
            window_m.set_layer_shell_margin(Edge::Left, left);
            window_m.set_layer_shell_margin(Edge::Top, top);
            Propagation::Stop
        });

        let drag_r = drag.clone();
        card.connect_button_release_event(move |_, ev| {
            if ev.button() == 1 {
                drag_r.borrow_mut().active = false;
            }
            Propagation::Proceed
        });
    }

    // ---- 按钮 ----
    let finish = {
        let decision = decision.clone();
        let window = window.clone();
        move |d: Decision| {
            decision.set(Some(d));
            window.close();
        }
    };

    let finish_a = finish.clone();
    let settings_a = settings.clone();
    accept_btn.connect_clicked(move |_| {
        // 只有用户明确点「接受」才开启免询问窗口（超时自动同意不算）
        if !gate::is_input_stopped() {
            let s = settings_a.borrow();
            if s.trust_enabled
                && let Err(e) = gate::grant_trust(s.trust_secs)
            {
                eprintln!("agentdesk-gate: 写入免询问标志失败: {e}");
            }
        }
        finish_a(Decision::Accept);
    });
    let finish_r = finish.clone();
    reject_btn.connect_clicked(move |_| finish_r(Decision::Reject));
    let finish_s = finish.clone();
    stop_btn.connect_clicked(move |_| {
        if let Err(e) = gate::stop_input("gate: 用户点击「拒绝并停止」") {
            eprintln!("agentdesk-gate: 写入急停标志失败: {e}");
        }
        finish_s(Decision::Reject);
    });

    let waited = Rc::new(Cell::new(false));
    {
        let title_c = title.clone();
        let action_label_c = action_label.clone();
        let detail_label_c = detail_label.clone();
        let waited_c = waited.clone();
        let lang_c = lang.clone();
        let centered_c = centered.clone();
        let settings_box_c = settings_box.clone();
        wait_btn.connect_clicked(move |btn| {
            if waited_c.replace(true) {
                return;
            }
            title_c.set_text(texts(lang_c.get()).waiting_title);
            action_label_c.hide();
            detail_label_c.hide();
            settings_box_c.hide();
            btn.hide();
            // 收起后重新水平居中（若用户尚未拖动过）
            centered_c.set(false);
        });
    }

    // ---- 设置面板交互 ----
    let save_settings_now = {
        let settings_s = settings.clone();
        let hint_s = settings_hint.clone();
        let lang_s = lang.clone();
        move || match gate::save_settings(&settings_s.borrow()) {
            Ok(_) => hint_s.set_text(texts(lang_s.get()).hint_saved),
            Err(e) => {
                eprintln!("agentdesk-gate: 保存设置失败: {e}");
                hint_s.set_text(&format!("{}{e}", texts(lang_s.get()).hint_error_prefix));
            }
        }
    };

    // 切换语言：更新全部文案并即时保存
    let apply_lang = {
        let title_c = title.clone();
        let count_c = count.clone();
        let accept_b = accept_btn.clone();
        let reject_b = reject_btn.clone();
        let stop_b = stop_btn.clone();
        let wait_b = wait_btn.clone();
        let done_b = done_btn_opt.clone();
        let def_label_c = def_label.clone();
        let time_label_c = time_label.clone();
        let trust_label_c = trust_label.clone();
        let trust_time_label_c = trust_time_label.clone();
        let trust_on_c = trust_on_chip.clone();
        let trust_off_c = trust_off_chip.clone();
        let trust_value_c = trust_time_value.clone();
        let trust_note_c = trust_note.clone();
        let lang_label_c = lang_label.clone();
        let accept_chip_c = accept_chip.clone();
        let reject_chip_c = reject_chip.clone();
        let time_value_c = time_value.clone();
        let hint_c = settings_hint.clone();
        let gear_c = gear_btn.clone();
        let waited_c = waited.clone();
        let default_c = default.clone();
        let deadline_c = deadline.clone();
        let settings_c = settings.clone();
        move |l: Lang| {
            let t = texts(l);
            title_c.set_text(if settings_only {
                t.settings_title
            } else if waited_c.get() {
                t.waiting_title
            } else {
                t.request_title
            });
            accept_b.set_label(t.btn_accept);
            reject_b.set_label(t.btn_reject);
            stop_b.set_label(t.btn_reject_stop);
            stop_b.set_tooltip_text(Some(t.stop_tooltip));
            wait_b.set_label(t.btn_wait);
            if let Some(b) = &done_b {
                b.set_label(t.btn_done);
            }
            def_label_c.set_text(t.default_action_label);
            time_label_c.set_text(t.wait_time_label);
            trust_label_c.set_text(t.trust_label);
            trust_time_label_c.set_text(t.trust_time_label);
            trust_on_c.set_label(t.word_on);
            trust_off_c.set_label(t.word_off);
            let trust_secs = settings_c.borrow().trust_secs;
            trust_value_c.set_text(&duration_text(l, trust_secs));
            trust_note_c.set_text(&trust_note_text(l, trust_secs));
            lang_label_c.set_text(t.language_label);
            accept_chip_c.set_label(t.word_accept);
            reject_chip_c.set_label(t.word_reject);
            time_value_c.set_text(&seconds_text(l, settings_c.borrow().timeout_secs));
            hint_c.set_text(t.hint_initial);
            gear_c.set_tooltip_text(Some(t.gear_tooltip));
            let remaining = deadline_c.get().saturating_duration_since(Instant::now());
            count_c.set_text(&countdown_text(l, remaining, default_c.get()));
        }
    };
    {
        let sb = settings_box.clone();
        gear_btn.connect_clicked(move |_| {
            if sb.get_visible() {
                sb.hide();
            } else {
                sb.show_all();
            }
        });
    }
    {
        let lang_c = lang.clone();
        let apply = apply_lang.clone();
        let hint_c = settings_hint.clone();
        lang_combo.connect_changed(move |c| {
            let new = if c.active() == Some(1) {
                Lang::En
            } else {
                Lang::Zh
            };
            if new == lang_c.get() {
                return;
            }
            lang_c.set(new);
            if let Err(e) = gate::save_language(new.core()) {
                eprintln!("agentdesk-gate: 保存语言失败: {e}");
                hint_c.set_text(&format!("{}{e}", texts(new).hint_error_prefix));
            }
            apply(new);
        });
    }

    for (chip, decision_new) in [
        (&accept_chip, Decision::Accept),
        (&reject_chip, Decision::Reject),
    ] {
        let default_c = default.clone();
        let settings_c = settings.clone();
        let accept_c = accept_chip.clone();
        let reject_c = reject_chip.clone();
        let count_c = count.clone();
        let deadline_c = deadline.clone();
        let lang_c = lang.clone();
        let save_c = save_settings_now.clone();
        chip.connect_clicked(move |_| {
            default_c.set(decision_new);
            settings_c.borrow_mut().default_action = match decision_new {
                Decision::Accept => DefaultAction::Accept,
                Decision::Reject => DefaultAction::Reject,
            };
            refresh_chips(&accept_c, &reject_c, decision_new);
            let remaining = deadline_c.get().saturating_duration_since(Instant::now());
            count_c.set_text(&countdown_text(lang_c.get(), remaining, decision_new));
            save_c();
        });
    }

    let adjust_timeout = {
        let settings_t = settings.clone();
        let deadline_t = deadline.clone();
        let count_t = count.clone();
        let value_t = time_value.clone();
        let default_t = default.clone();
        let lang_t = lang.clone();
        let save_t = save_settings_now.clone();
        Rc::new(move |delta: i64| {
            let mut s = settings_t.borrow_mut();
            let new = (s.timeout_secs as i64 + delta).clamp(5, 300) as u64;
            if new == s.timeout_secs {
                return;
            }
            s.timeout_secs = new;
            drop(s);
            // 正在倒计时也按新时长重新计时
            deadline_t.set(Instant::now() + Duration::from_secs(new));
            value_t.set_text(&seconds_text(lang_t.get(), new));
            count_t.set_text(&countdown_text(
                lang_t.get(),
                Duration::from_secs(new),
                default_t.get(),
            ));
            save_t();
        })
    };
    {
        let a = adjust_timeout.clone();
        minus_btn.connect_clicked(move |_| a(-5));
    }
    {
        let a = adjust_timeout.clone();
        plus_btn.connect_clicked(move |_| a(5));
    }

    // 免询问开关：关闭时禁用时长行；请求弹窗里同步显隐底部提示
    let refresh_trust_ui = {
        let settings_t = settings.clone();
        let note_t = trust_note.clone();
        let row_t = trust_time_row.clone();
        let value_t = trust_time_value.clone();
        let lang_t = lang.clone();
        let on_t = trust_on_chip.clone();
        let off_t = trust_off_chip.clone();
        let save_t = save_settings_now.clone();
        Rc::new(move |enabled: bool| {
            settings_t.borrow_mut().trust_enabled = enabled;
            refresh_trust_chips(&on_t, &off_t, enabled);
            row_t.set_sensitive(enabled);
            let secs = settings_t.borrow().trust_secs;
            value_t.set_text(&duration_text(lang_t.get(), secs));
            note_t.set_text(&trust_note_text(lang_t.get(), secs));
            if !settings_only && enabled {
                note_t.show();
            } else {
                note_t.hide();
            }
            save_t();
        })
    };
    {
        let r = refresh_trust_ui.clone();
        trust_on_chip.connect_clicked(move |_| r(true));
    }
    {
        let r = refresh_trust_ui.clone();
        trust_off_chip.connect_clicked(move |_| r(false));
    }

    let adjust_trust = {
        let settings_t = settings.clone();
        let value_t = trust_time_value.clone();
        let note_t = trust_note.clone();
        let lang_t = lang.clone();
        let save_t = save_settings_now.clone();
        Rc::new(move |delta: i64| {
            let mut s = settings_t.borrow_mut();
            let new = (s.trust_secs as i64 + delta).clamp(60, 3600) as u64;
            if new == s.trust_secs {
                return;
            }
            s.trust_secs = new;
            drop(s);
            value_t.set_text(&duration_text(lang_t.get(), new));
            note_t.set_text(&trust_note_text(lang_t.get(), new));
            save_t();
        })
    };
    {
        let a = adjust_trust.clone();
        trust_minus_btn.connect_clicked(move |_| a(-60));
    }
    {
        let a = adjust_trust.clone();
        trust_plus_btn.connect_clicked(move |_| a(60));
    }

    window.connect_destroy({
        let d = decision.clone();
        move |_| {
            if d.get().is_none() {
                d.set(Some(Decision::Reject));
            }
            gtk::main_quit();
        }
    });

    // ---- 倒计时（设置模式下不生效） ----
    if !settings_only {
        let count_c = count.clone();
        let decision_c = decision.clone();
        let window_c = window.clone();
        let default_c = default.clone();
        let deadline_c = deadline.clone();
        let lang_c = lang.clone();
        gtk::glib::timeout_add_seconds_local(1, move || {
            // 外部（CLI / MCP / 其它弹窗）开启全局急停时，本弹窗立即按拒绝关闭
            if gate::is_input_stopped() {
                decision_c.set(Some(Decision::Reject));
                window_c.close();
                return gtk::glib::ControlFlow::Break;
            }
            let remaining = deadline_c.get().saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                decision_c.set(Some(default_c.get()));
                window_c.close();
                return gtk::glib::ControlFlow::Break;
            }
            count_c.set_text(&countdown_text(lang_c.get(), remaining, default_c.get()));
            gtk::glib::ControlFlow::Continue
        });
    }

    window.show_all();
    if settings_only {
        // show_all 会覆盖创建阶段的 hide，这里重新收起设置模式下不需要的元素
        gear_btn.hide();
        count.hide();
        action_label.hide();
        trust_note.hide();
        settings_box.show_all();
    } else {
        settings_box.hide();
        if !trust0_enabled {
            trust_note.hide();
        }
    }
    if args.detail.is_empty() {
        detail_label.hide();
    }

    gtk::main();
    let code = if settings_only {
        0
    } else {
        match decision.get() {
            Some(d) => d.exit_code(),
            None => 3,
        }
    };
    std::process::exit(code);
}

// ---- 高亮标注模式 ----

use std::sync::atomic::{AtomicBool, Ordering};

static HL_HIDE_REQ: AtomicBool = AtomicBool::new(false);
static HL_SHOW_REQ: AtomicBool = AtomicBool::new(false);
static HL_QUIT_REQ: AtomicBool = AtomicBool::new(false);

extern "C" fn hl_on_hide(_: libc::c_int) {
    HL_HIDE_REQ.store(true, Ordering::Relaxed);
}

extern "C" fn hl_on_show(_: libc::c_int) {
    HL_SHOW_REQ.store(true, Ordering::Relaxed);
}

extern "C" fn hl_on_quit(_: libc::c_int) {
    HL_QUIT_REQ.store(true, Ordering::Relaxed);
}

fn draw_highlight_box(cr: &gtk::cairo::Context, bx: f64, by: f64, w: f64, h: f64) {
    let inset = 1.5_f64;
    let x = bx + inset;
    let y = by + inset;
    let rw = (w - inset * 2.0).max(1.0);
    let rh = (h - inset * 2.0).max(1.0);
    let radius = 6.0_f64.min(rw / 2.0).min(rh / 2.0);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + rw - radius, y + radius, radius, -pi / 2.0, 0.0);
    cr.arc(x + rw - radius, y + rh - radius, radius, 0.0, pi / 2.0);
    cr.arc(x + radius, y + rh - radius, radius, pi / 2.0, pi);
    cr.arc(x + radius, y + radius, radius, pi, pi * 1.5);
    cr.close_path();
    cr.set_source_rgba(1.0, 0.72, 0.42, 0.12);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 0.72, 0.42, 0.95);
    cr.set_line_width(2.5);
    let _ = cr.stroke();
}

fn highlight_main(args: &Args) -> ! {
    let (Some(x), Some(y), Some(width), Some(height)) = (args.x, args.y, args.width, args.height)
    else {
        eprintln!("agentdesk-gate: highlight 需要 --x --y --width --height");
        std::process::exit(3);
    };
    if width == 0 || height == 0 {
        eprintln!("agentdesk-gate: highlight 宽高必须大于 0");
        std::process::exit(3);
    }
    if gtk::init().is_err() {
        eprintln!("agentdesk-gate: GTK 初始化失败（没有可用的图形会话？）");
        std::process::exit(3);
    }
    install_css();

    let rect_w = width as i32;
    let rect_h = height as i32;
    let cx = x + rect_w / 2;
    let cy = y + rect_h / 2;
    let display = gtk::gdk::Display::default();
    // 目标显示器：bbox 中心（退化到左上角）所在的显示器，否则主显示器
    let monitor = display.as_ref().and_then(|d| {
        d.monitor_at_point(cx, cy)
            .or_else(|| d.monitor_at_point(x, y))
            .or_else(|| d.primary_monitor())
            .or_else(|| d.monitor(0))
    });
    let (mon_x, mon_y, mon_w, mon_h) = monitor
        .as_ref()
        .map(|m| {
            let g = m.geometry();
            (g.x(), g.y(), g.width().max(1), g.height().max(1))
        })
        .unwrap_or((0, 0, 1920, 1080));
    let local_x = x - mon_x;
    let local_y = y - mon_y;

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.style_context().add_class("hl-window");
    window.set_title("agentdesk-highlight");
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.set_accept_focus(false);
    window.set_app_paintable(true);
    if let Some(screen) = gtk::gdk::Screen::default() {
        window.set_visual(screen.rgba_visual().as_ref());
    }

    let label_text = args.text.trim();
    let has_label = !label_text.is_empty();
    let label = gtk::Label::new(Some(label_text));
    label.style_context().add_class("hl-label");
    label.set_line_wrap(true);
    label.set_max_width_chars(40);
    label.set_xalign(0.0);
    let (lw, lh) = if has_label {
        let (w, h) = label.size_request();
        let (w, h) = if w > 1 && h > 1 {
            (w, h)
        } else {
            let est_w = label_text
                .chars()
                .map(|c| if c.is_ascii() { 7 } else { 14 })
                .sum::<i32>()
                .clamp(40, 320);
            (est_w + 24, 26)
        };
        // GtkFixed 只按最小宽度分配子控件；显式设尺寸，避免换行标签被压成一字一列
        label.set_size_request(w, h);
        (w, h)
    } else {
        (0, 0)
    };
    let gap = 6;
    let label_block = if has_label { lh + gap } else { 0 };
    // 表面覆盖整个目标显示器（局部坐标绘制），避免面板/停靠栏的 exclusive zone 干扰定位
    let box_x = local_x;
    let box_y = local_y;
    // 标签默认在框上方；贴近屏幕顶部时放到框下方；横向/纵向夹在显示器范围内
    let label_above = !has_label || local_y >= label_block + 4;
    let label_x = local_x.clamp(0, (mon_w - lw).max(0));
    let mut label_y = if label_above {
        (local_y - lh - gap).max(0)
    } else {
        local_y + rect_h + gap
    };
    if label_y + lh > mon_h {
        label_y = (mon_h - lh).max(0);
    }

    let layered = is_supported();
    if layered {
        window.init_layer_shell();
        window.set_namespace("agentdesk-highlight");
        window.set_layer(Layer::Overlay);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        // exclusive_zone = -1：不被面板/停靠栏的保留区推移，铺满整个显示器输出
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        if let Some(m) = monitor.as_ref() {
            window.set_monitor(m);
        }
    } else {
        eprintln!("agentdesk-gate: 不支持 layer-shell，高亮降级为普通窗口");
        window.set_keep_above(true);
        window.move_(mon_x, mon_y);
    }
    window.set_default_size(mon_w, mon_h);

    let fixed = gtk::Fixed::new();
    let area = gtk::DrawingArea::new();
    area.set_size_request(mon_w, mon_h);
    let (bx, by, dw, dh) = (box_x as f64, box_y as f64, rect_w as f64, rect_h as f64);
    area.connect_draw(move |_, cr| {
        draw_highlight_box(cr, bx, by, dw, dh);
        Propagation::Stop
    });
    fixed.put(&area, 0, 0);
    if has_label {
        fixed.put(&label, label_x, label_y);
    }
    window.add(&fixed);

    // 鼠标穿透：输入区域设为空；键盘不抢占（KeyboardMode::None / 不接受焦点）
    window.show_all();
    window.input_shape_combine_region(Some(&gtk::cairo::Region::create()));

    let pid_file = agentdesk_core::highlight::register_pid();
    window.connect_destroy(move |_| {
        if let Some(p) = &pid_file {
            agentdesk_core::highlight::unregister_pid(p);
        }
        gtk::main_quit();
    });

    // 截图协同信号：仅写原子标志，由主循环轮询（信号处理函数需异步信号安全）
    // SAFETY: 处理函数只做原子写；注册的是合法的 C 函数指针
    unsafe {
        libc::signal(
            agentdesk_core::highlight::SIG_HIDE,
            hl_on_hide as *const () as libc::sighandler_t,
        );
        libc::signal(
            agentdesk_core::highlight::SIG_SHOW,
            hl_on_show as *const () as libc::sighandler_t,
        );
        libc::signal(libc::SIGTERM, hl_on_quit as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, hl_on_quit as *const () as libc::sighandler_t);
    }
    let w_poll = window.clone();
    gtk::glib::timeout_add_local(Duration::from_millis(30), move || {
        if HL_QUIT_REQ.swap(false, Ordering::Relaxed) {
            w_poll.close();
            return gtk::glib::ControlFlow::Break;
        }
        if HL_HIDE_REQ.swap(false, Ordering::Relaxed) {
            w_poll.hide();
        }
        if HL_SHOW_REQ.swap(false, Ordering::Relaxed) {
            w_poll.show_all();
        }
        gtk::glib::ControlFlow::Continue
    });

    let duration = Duration::from_millis(args.duration_ms.clamp(
        agentdesk_core::highlight::MIN_DURATION_MS,
        agentdesk_core::highlight::MAX_DURATION_MS,
    ));
    let w_timeout = window.clone();
    gtk::glib::timeout_add_local(duration, move || {
        w_timeout.close();
        gtk::glib::ControlFlow::Break
    });

    gtk::main();
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_text_formats() {
        assert_eq!(duration_text(Lang::Zh, 300), "5 分钟");
        assert_eq!(duration_text(Lang::En, 300), "5 min");
        assert_eq!(duration_text(Lang::Zh, 90), "90 秒");
        assert_eq!(duration_text(Lang::En, 90), "90 s");
        assert_eq!(trust_note_text(Lang::Zh, 300), "接受后 5 分钟内不再询问");
        assert_eq!(
            trust_note_text(Lang::En, 300),
            "After Accept, no prompts for the next 5 min"
        );
    }
}
