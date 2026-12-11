//! agentdesk-gate：键鼠注入前的权限确认小窗。
//!
//! 由 agentdesk-core 的权限门拉起，等待用户选择，以退出码回传决定：
//! 0 = 接受，2 = 拒绝，3 = 异常（调用方按拒绝处理）。
//!
//! Wayland 下用 wlr-layer-shell 固定在屏幕顶部置顶显示，且不抢键盘焦点；
//! 不可用时降级为普通窗口（置顶尽力而为）。整个卡片可拖动。

// GTK 的可用信号有多个参数，统一用无类型闭包避免逐个标注
#![allow(clippy::type_complexity)]

use agentdesk_core::gate::{self, DefaultAction, GateSettings};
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

fn countdown_text(remaining: Duration, default: Decision) -> String {
    let suffix = match default {
        Decision::Accept => "同意",
        Decision::Reject => "拒绝",
    };
    format!("剩余 {}s · 超时自动{}", remaining.as_secs(), suffix)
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

fn main() {
    let args = Args::parse();
    let settings_only = args.settings;
    if !settings_only && args.action.is_none() {
        eprintln!("agentdesk-gate: 缺少 --action（空闲时调整参数请用 --settings）");
        std::process::exit(3);
    }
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
    gear_btn.set_tooltip_text(Some("修改默认动作与等待时间"));
    gear_btn.set_focus_on_click(false);
    let title = gtk::Label::new(Some(if settings_only {
        "agentdesk 设置"
    } else {
        "agentdesk 请求输入权限"
    }));
    title.style_context().add_class("gate-title");
    title.set_xalign(0.0);
    let count = gtk::Label::new(Some(&countdown_text(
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
    let def_label = gtk::Label::new(Some("超时默认动作"));
    def_label.style_context().add_class("gate-setting-label");
    let accept_chip = gtk::Button::with_label("同意");
    let reject_chip = gtk::Button::with_label("拒绝");
    for c in [&accept_chip, &reject_chip] {
        c.set_relief(gtk::ReliefStyle::None);
        c.set_focus_on_click(false);
        c.style_context().add_class("gate-chip");
    }
    def_row.pack_start(&def_label, false, false, 0);
    def_row.pack_start(&accept_chip, false, false, 0);
    def_row.pack_start(&reject_chip, false, false, 0);

    let time_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let time_label = gtk::Label::new(Some("超时等待"));
    time_label.style_context().add_class("gate-setting-label");
    let minus_btn = gtk::Button::with_label("−");
    let plus_btn = gtk::Button::with_label("+");
    for b in [&minus_btn, &plus_btn] {
        b.set_relief(gtk::ReliefStyle::None);
        b.set_focus_on_click(false);
        b.style_context().add_class("gate-step");
    }
    let time_value = gtk::Label::new(Some(&format!("{timeout0} 秒")));
    time_value.style_context().add_class("gate-setting-value");
    time_row.pack_start(&time_label, false, false, 0);
    time_row.pack_start(&minus_btn, false, false, 0);
    time_row.pack_start(&time_value, false, false, 0);
    time_row.pack_start(&plus_btn, false, false, 0);

    let settings_hint = gtk::Label::new(Some("改动立即保存到 config.toml"));
    settings_hint.style_context().add_class("gate-detail");
    settings_hint.set_xalign(0.0);

    settings_box.pack_start(&def_row, false, false, 0);
    settings_box.pack_start(&time_row, false, false, 0);
    settings_box.pack_start(&settings_hint, false, false, 0);
    refresh_chips(&accept_chip, &reject_chip, default0);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let accept_btn = gtk::Button::with_label("接受");
    let reject_btn = gtk::Button::with_label("拒绝");
    let wait_btn = gtk::Button::with_label("等待");
    for (b, cls) in [
        (&accept_btn, "accept"),
        (&reject_btn, "reject"),
        (&wait_btn, "wait"),
    ] {
        b.style_context().add_class("gate-btn");
        b.style_context().add_class(cls);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    buttons.pack_start(&spacer, true, true, 0);
    if settings_only {
        let done_btn = gtk::Button::with_label("完成");
        done_btn.style_context().add_class("gate-btn");
        done_btn.style_context().add_class("accept");
        let window_d = window.clone();
        done_btn.connect_clicked(move |_| window_d.close());
        buttons.pack_end(&done_btn, false, false, 0);
    } else {
        buttons.pack_end(&reject_btn, false, false, 0);
        buttons.pack_end(&accept_btn, false, false, 0);
        buttons.pack_end(&wait_btn, false, false, 0);
    }

    outer.pack_start(&title_row, false, false, 0);
    outer.pack_start(&action_label, false, false, 0);
    outer.pack_start(&detail_label, false, false, 0);
    outer.pack_start(&settings_box, false, false, 0);
    outer.pack_start(&buttons, false, false, 0);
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
    accept_btn.connect_clicked(move |_| finish_a(Decision::Accept));
    let finish_r = finish.clone();
    reject_btn.connect_clicked(move |_| finish_r(Decision::Reject));

    {
        let title_c = title.clone();
        let action_label_c = action_label.clone();
        let detail_label_c = detail_label.clone();
        let waited = Rc::new(Cell::new(false));
        let centered_c = centered.clone();
        let settings_box_c = settings_box.clone();
        wait_btn.connect_clicked(move |btn| {
            if waited.replace(true) {
                return;
            }
            title_c.set_text("agentdesk · 等待中");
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
        move || match gate::save_settings(&settings_s.borrow()) {
            Ok(_) => hint_s.set_text("已保存，立即生效"),
            Err(e) => {
                eprintln!("agentdesk-gate: 保存设置失败: {e}");
                hint_s.set_text(&format!("保存失败：{e}"));
            }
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
        let save_c = save_settings_now.clone();
        chip.connect_clicked(move |_| {
            default_c.set(decision_new);
            settings_c.borrow_mut().default_action = match decision_new {
                Decision::Accept => DefaultAction::Accept,
                Decision::Reject => DefaultAction::Reject,
            };
            refresh_chips(&accept_c, &reject_c, decision_new);
            let remaining = deadline_c.get().saturating_duration_since(Instant::now());
            count_c.set_text(&countdown_text(remaining, decision_new));
            save_c();
        });
    }

    let adjust_timeout = {
        let settings_t = settings.clone();
        let deadline_t = deadline.clone();
        let count_t = count.clone();
        let value_t = time_value.clone();
        let default_t = default.clone();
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
            value_t.set_text(&format!("{new} 秒"));
            count_t.set_text(&countdown_text(Duration::from_secs(new), default_t.get()));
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
        gtk::glib::timeout_add_seconds_local(1, move || {
            let remaining = deadline_c.get().saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                decision_c.set(Some(default_c.get()));
                window_c.close();
                return gtk::glib::ControlFlow::Break;
            }
            count_c.set_text(&countdown_text(remaining, default_c.get()));
            gtk::glib::ControlFlow::Continue
        });
    }

    window.show_all();
    if settings_only {
        settings_box.show_all();
    } else {
        settings_box.hide();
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
