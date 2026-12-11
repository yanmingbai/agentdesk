//! agentdesk-gate：键鼠注入前的权限确认小窗。
//!
//! 由 agentdesk-core 的权限门拉起，等待用户选择，以退出码回传决定：
//! 0 = 接受，2 = 拒绝，3 = 异常（调用方按拒绝处理）。
//!
//! Wayland 下用 wlr-layer-shell 固定在屏幕顶部置顶显示，且不抢键盘焦点；
//! 不可用时降级为普通窗口（置顶尽力而为）。整个卡片可拖动。

// GTK 的可用信号有多个参数，统一用无类型闭包避免逐个标注
#![allow(clippy::type_complexity)]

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
    /// 请求说明（展示给用户，不含敏感内容）
    #[arg(long)]
    action: String,
    /// 附加信息，如目标窗口标题
    #[arg(long, default_value = "")]
    detail: String,
    /// 超时秒数；超时未操作则按默认动作执行
    #[arg(long, default_value_t = 15)]
    timeout_secs: u64,
    /// 超时默认动作
    #[arg(long, value_parser = ["accept", "reject"], default_value = "reject")]
    default: String,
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

fn main() {
    let args = Args::parse();
    let default = match args.default.as_str() {
        "accept" => Decision::Accept,
        _ => Decision::Reject,
    };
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
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let title = gtk::Label::new(Some("agentdesk 请求输入权限"));
    title.style_context().add_class("gate-title");
    title.set_xalign(0.0);
    let count = gtk::Label::new(Some(&countdown_text(
        Duration::from_secs(args.timeout_secs.max(1)),
        default,
    )));
    count.style_context().add_class("gate-count");
    count.set_xalign(1.0);
    title_row.pack_start(&title, true, true, 0);
    title_row.pack_end(&count, false, false, 0);

    let action_label = gtk::Label::new(Some(&args.action));
    action_label.style_context().add_class("gate-action");
    action_label.set_xalign(0.0);
    action_label.set_line_wrap(true);
    action_label.set_max_width_chars(48);

    let detail_label = gtk::Label::new(Some(&args.detail));
    detail_label.style_context().add_class("gate-detail");
    detail_label.set_xalign(0.0);
    detail_label.set_line_wrap(true);
    detail_label.set_max_width_chars(52);
    if args.detail.is_empty() {
        detail_label.hide();
    }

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
    buttons.pack_end(&reject_btn, false, false, 0);
    buttons.pack_end(&accept_btn, false, false, 0);
    buttons.pack_end(&wait_btn, false, false, 0);

    outer.pack_start(&title_row, false, false, 0);
    outer.pack_start(&action_label, false, false, 0);
    outer.pack_start(&detail_label, false, false, 0);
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
        wait_btn.connect_clicked(move |btn| {
            if waited.replace(true) {
                return;
            }
            title_c.set_text("agentdesk · 等待中");
            action_label_c.hide();
            detail_label_c.hide();
            btn.hide();
            // 收起后重新水平居中（若用户尚未拖动过）
            centered_c.set(false);
        });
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

    // ---- 倒计时 ----
    let deadline = Instant::now() + Duration::from_secs(args.timeout_secs.max(1));
    {
        let count_c = count.clone();
        let decision_c = decision.clone();
        let window_c = window.clone();
        gtk::glib::timeout_add_seconds_local(1, move || {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                decision_c.set(Some(default));
                window_c.close();
                return gtk::glib::ControlFlow::Break;
            }
            count_c.set_text(&countdown_text(remaining, default));
            gtk::glib::ControlFlow::Continue
        });
    }

    window.show_all();

    gtk::main();
    let code = match decision.get() {
        Some(d) => d.exit_code(),
        None => 3,
    };
    std::process::exit(code);
}
