use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk4::cairo;
use gtk4::gdk::{Key, Rectangle};
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerFocus, EventControllerKey,
    EventControllerMotion, EventControllerScroll, EventControllerScrollFlags, GestureClick,
    Orientation, Popover, PositionType, Widget,
};

use crate::i18n::tr;
use crate::state::Lang;

const R: f64 = 30.0;
const N: usize = 48;
const DURATION_MS: f64 = 780.0;
const HOVER_T: f64 = 0.1;
const WAKE_DELAY_MS: u64 = 600;
const MENU_DELAY_MS: u64 = 250;

/// OutBack(overshoot = 1.9) поверх x² (Патч 73.2 из installer/power.py).
fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let p = x * x - 1.0;
    let s = 1.9;
    p * p * ((s + 1.0) * p + s) + 1.0
}

/// Рисует кольцо и спиральный хвост логотипа в локальных координатах (t=0 -> Орбита, t=1 -> ⏻).
pub fn draw_orbit_at(cr: &cairo::Context, t: f64) {
    let e = ease(t);
    let s_deg = -10.0 - 40.0 * e;
    let f_deg = 262.0 - 32.0 * e;

    cr.set_line_width(8.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);

    // Синее кольцо (#2E9FF0)
    cr.set_source_rgb(0x2E as f64 / 255.0, 0x9F as f64 / 255.0, 0xF0 as f64 / 255.0);
    cr.new_path();
    cr.arc(0.0, 0.0, R, s_deg.to_radians(), f_deg.to_radians());
    let _ = cr.stroke();

    // Коралловый хвост (#FF6A5C), сматывающийся в вертикаль ⏻
    cr.set_source_rgb(0xFF as f64 / 255.0, 0x6A as f64 / 255.0, 0x5C as f64 / 255.0);
    cr.new_path();
    for i in 0..=N {
        let u = i as f64 / N as f64;
        let k = ease((t - 0.3 * u) / 0.7);
        let th = (285.0 + 65.0 * u + (270.0 - 285.0 - 65.0 * u) * k).to_radians();
        let r0 = R * 1.9_f64.powf(u);
        let r = r0 + (36.0 - 30.0 * u - r0) * k;
        let x = r * th.cos();
        let y = r * th.sin();
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
}

struct AnimState {
    t: f64,
    start_t: f64,
    target_t: f64,
    started_at: Instant,
    duration_ms: f64,
    running: bool,
}

pub struct PowerLogo {
    pub widget: DrawingArea,
    btn_saver: Button,
    btn_reboot: Button,
    btn_off: Button,
}

impl PowerLogo {
    pub fn new(
        on_saver: Rc<dyn Fn()>,
        on_reboot: Rc<dyn Fn()>,
        on_poweroff: Rc<dyn Fn()>,
        kb_mode: Rc<Cell<bool>>,
    ) -> Self {
        let area = DrawingArea::new();
        area.set_content_width(44);
        area.set_content_height(44);
        area.set_size_request(44, 44);
        area.set_focusable(true);
        area.set_cursor_from_name(Some("pointer"));

        // Плоское меню питания без стандартной кнопки-рамки вокруг логотипа
        let pop = Popover::new();
        pop.set_parent(&area);
        pop.set_has_arrow(false);
        pop.set_position(PositionType::Bottom);
        pop.set_halign(Align::Start);
        pop.set_pointing_to(Some(&Rectangle::new(0, 44, 1, 6)));

        let menu_box = GtkBox::new(Orientation::Vertical, 2);
        let btn_saver = Self::make_item();
        let sep = GtkBox::new(Orientation::Horizontal, 0);
        sep.add_css_class("menu-sep");
        let btn_reboot = Self::make_item();
        let btn_off = Self::make_item();

        menu_box.append(&btn_saver);
        menu_box.append(&sep);
        menu_box.append(&btn_reboot);
        menu_box.append(&btn_off);
        pop.set_child(Some(&menu_box));

        area.connect_destroy({
            let pop = pop.clone();
            move |_| pop.unparent()
        });

        let anim = Rc::new(RefCell::new(AnimState {
            t: 0.0,
            start_t: 0.0,
            target_t: 0.0,
            started_at: Instant::now(),
            duration_ms: 1.0,
            running: false,
        }));
        let under_mouse = Rc::new(Cell::new(false));
        let kbd_focus = Rc::new(Cell::new(false));
        let opening = Rc::new(Cell::new(false));
        let hidden_at: Rc<RefCell<Option<Instant>>> = Rc::new(RefCell::new(None));

        {
            let anim = anim.clone();
            let kbd_focus = kbd_focus.clone();
            area.set_draw_func(move |w, cr, width, height| {
                let wf = width as f64;
                let hf = height as f64;
                if w.has_focus() && kbd_focus.get() {
                    cr.set_source_rgb(0x2E as f64 / 255.0, 0x9F as f64 / 255.0, 0xF0 as f64 / 255.0);
                    cr.set_line_width(1.5);
                    let r = wf.min(hf) * 0.5 - 1.0;
                    cr.new_path();
                    cr.arc(wf * 0.5, hf * 0.5, r, 0.0, 2.0 * PI);
                    let _ = cr.stroke();
                }
                let k = wf.min(hf) / 100.13;
                cr.scale(k, k);
                cr.translate(37.0, 50.13);
                draw_orbit_at(cr, anim.borrow().t);
            });
        }

        let go: Rc<dyn Fn(f64)> = {
            let anim = anim.clone();
            let area = area.clone();
            Rc::new(move |target: f64| {
                let already_running = {
                    let mut a = anim.borrow_mut();
                    let cur = a.t;
                    a.start_t = cur;
                    a.target_t = target;
                    a.duration_ms = (DURATION_MS * (target - cur).abs()).max(1.0);
                    a.started_at = Instant::now();
                    let was = a.running;
                    a.running = true;
                    was
                };
                if !already_running {
                    let anim_c = anim.clone();
                    let area_c = area.clone();
                    glib::timeout_add_local(Duration::from_millis(16), move || {
                        let mut a = anim_c.borrow_mut();
                        let elapsed = a.started_at.elapsed().as_secs_f64() * 1000.0;
                        if elapsed >= a.duration_ms {
                            a.t = a.target_t;
                            a.running = false;
                            drop(a);
                            area_c.queue_draw();
                            glib::ControlFlow::Break
                        } else {
                            let u = (elapsed / a.duration_ms).clamp(0.0, 1.0);
                            a.t = a.start_t + (a.target_t - a.start_t) * u;
                            drop(a);
                            area_c.queue_draw();
                            glib::ControlFlow::Continue
                        }
                    });
                }
            })
        };

        // Закрытие меню -> обратный морф в логотип
        {
            let hidden_at = hidden_at.clone();
            let under_mouse = under_mouse.clone();
            let go = go.clone();
            pop.connect_closed(move |_| {
                *hidden_at.borrow_mut() = Some(Instant::now());
                go(if under_mouse.get() { HOVER_T } else { 0.0 });
            });
        }

        let open_menu: Rc<dyn Fn()> = {
            let opening = opening.clone();
            let pop = pop.clone();
            let hidden_at = hidden_at.clone();
            let go = go.clone();
            Rc::new(move || {
                if opening.get() || pop.is_visible() {
                    return;
                }
                if let Some(t0) = *hidden_at.borrow() {
                    if t0.elapsed() < Duration::from_millis(250) {
                        return;
                    }
                }
                opening.set(true);
                go(1.0);
                let opening_c = opening.clone();
                let pop_c = pop.clone();
                glib::timeout_add_local_once(Duration::from_millis(MENU_DELAY_MS), move || {
                    opening_c.set(false);
                    pop_c.popup();
                });
            })
        };

        // Наведение мыши: хвост чуть тянется к центру («я кнопка»)
        {
            let motion = EventControllerMotion::new();
            let um_e = under_mouse.clone();
            let pop_e = pop.clone();
            let op_e = opening.clone();
            let go_e = go.clone();
            motion.connect_enter(move |_, _, _| {
                um_e.set(true);
                if !pop_e.is_visible() && !op_e.get() {
                    go_e(HOVER_T);
                }
            });
            let um_l = under_mouse;
            let pop_l = pop.clone();
            let op_l = opening;
            let go_l = go;
            motion.connect_leave(move |_| {
                um_l.set(false);
                if !pop_l.is_visible() && !op_l.get() {
                    go_l(0.0);
                }
            });
            area.add_controller(motion);
        }

        // Клик левой кнопкой
        {
            let click = GestureClick::new();
            click.set_button(1);
            let om = open_menu.clone();
            let kb_m = kb_mode.clone();
            let kf = kbd_focus.clone();
            let area_c = area.clone();
            click.connect_pressed(move |_, _, _, _| {
                kb_m.set(false);
                kf.set(false);
                area_c.queue_draw();
                om();
            });
            area.add_controller(click);
        }

        // Space / Enter с клавиатуры
        {
            let key = EventControllerKey::new();
            let om = open_menu;
            key.connect_key_pressed(move |_, keyval, _, _| {
                if matches!(keyval, Key::space | Key::Return | Key::KP_Enter) {
                    om();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            area.add_controller(key);
        }

        // Кольцо фокуса — только при переходе по Tab/Shift+Tab
        {
            let foc = EventControllerFocus::new();
            let kf_in = kbd_focus.clone();
            let kb_m = kb_mode.clone();
            let area_in = area.clone();
            foc.connect_enter(move |_| {
                kf_in.set(kb_m.get());
                area_in.queue_draw();
            });
            let kf_out = kbd_focus;
            let area_out = area.clone();
            foc.connect_leave(move |_| {
                kf_out.set(false);
                area_out.queue_draw();
            });
            area.add_controller(foc);
        }

        {
            let pop_c = pop.clone();
            btn_saver.connect_clicked(move |_| {
                pop_c.popdown();
                on_saver();
            });
        }
        {
            let pop_c = pop.clone();
            btn_reboot.connect_clicked(move |_| {
                pop_c.popdown();
                on_reboot();
            });
        }
        {
            let pop_c = pop;
            btn_off.connect_clicked(move |_| {
                pop_c.popdown();
                on_poweroff();
            });
        }

        Self {
            widget: area,
            btn_saver,
            btn_reboot,
            btn_off,
        }
    }

    fn make_item() -> Button {
        let b = Button::new();
        b.add_css_class("menu-item");
        if let Some(lbl) = b.child().and_then(|c| c.downcast::<gtk4::Label>().ok()) {
            lbl.set_xalign(0.0);
        }
        b
    }

    pub fn retranslate(&self, lang: Lang) {
        self.widget.set_tooltip_text(Some(tr(lang, "power_tip")));
        self.btn_saver.set_label(tr(lang, "saver"));
        self.btn_reboot.set_label(tr(lang, "reboot"));
        self.btn_off.set_label(tr(lang, "power_off"));
        for b in [&self.btn_saver, &self.btn_reboot, &self.btn_off] {
            if let Some(lbl) = b.child().and_then(|c| c.downcast::<gtk4::Label>().ok()) {
                lbl.set_xalign(0.0);
            }
        }
    }
}

// ─────────────────────────── Заставка (Screensaver) ───────────────────────────

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let mut buf = [0u8; 8];
        if let Ok(mut f) = fs::File::open("/dev/urandom") {
            let _ = f.read_exact(&mut buf);
        }
        let seed = u64::from_le_bytes(buf);
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        let span = (hi - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }
}

struct Star {
    x: f64,
    y: f64,
    s: f64,
    r: f64,
    vx: f64,
    vy: f64,
    rot: f64,
    vr: f64,
    al: f64,
}

struct SaverData {
    stars: Vec<Star>,
    last_w: i32,
    last_h: i32,
    zone: String,
    lang: Lang,
    armed: bool,
    active: bool,
    last_tick: Instant,
    minute: i32,
    shift_x: i32,
    shift_y: i32,
    prev_focus: Option<Widget>,
    rng: Rng,
}

impl SaverData {
    fn seed(&mut self, w: f64, h: f64) {
        let n = ((w * h / 60000.0).round() as usize).clamp(8, 18);
        self.stars.clear();
        for _ in 0..n {
            let s = 36.0 + self.rng.f64() * 130.0;
            let r = 0.34 * s;
            let a = self.rng.f64() * 2.0 * PI;
            let v = 6.0 + s * 0.16;
            let mut x = r;
            let mut y = r;
            for _ in 0..80 {
                x = r + self.rng.f64() * (w - 2.0 * r).max(1.0);
                y = r + self.rng.f64() * (h - 2.0 * r).max(1.0);
                if self
                    .stars
                    .iter()
                    .all(|q| (q.x - x).hypot(q.y - y) >= q.r + r + 6.0)
                {
                    break;
                }
            }
            self.stars.push(Star {
                x,
                y,
                s,
                r,
                vx: a.cos() * v,
                vy: a.sin() * v,
                rot: self.rng.f64() * 360.0,
                vr: (self.rng.f64() - 0.5) * 14.0,
                al: 0.10 + 0.45 * (s - 36.0) / 130.0,
            });
        }
        self.stars
            .sort_by(|a, b| a.s.partial_cmp(&b.s).unwrap_or(std::cmp::Ordering::Equal));
    }

    fn step(&mut self, dt: f64, w: f64, h: f64) {
        for p in &mut self.stars {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.rot += p.vr * dt;
            if p.x < p.r {
                p.x = p.r;
                p.vx = p.vx.abs();
            } else if p.x > w - p.r {
                p.x = w - p.r;
                p.vx = -p.vx.abs();
            }
            if p.y < p.r {
                p.y = p.r;
                p.vy = p.vy.abs();
            } else if p.y > h - p.r {
                p.y = h - p.r;
                p.vy = -p.vy.abs();
            }
        }
        let len = self.stars.len();
        for i in 0..len {
            for j in (i + 1)..len {
                let dx = self.stars[j].x - self.stars[i].x;
                let dy = self.stars[j].y - self.stars[i].y;
                let d = dx.hypot(dy);
                let lim = self.stars[i].r + self.stars[j].r - 1.0;
                if d >= lim || d == 0.0 {
                    continue;
                }
                let nx = dx / d;
                let ny = dy / d;
                let push = (lim - d) * 0.5;
                self.stars[i].x -= nx * push;
                self.stars[i].y -= ny * push;
                self.stars[j].x += nx * push;
                self.stars[j].y += ny * push;

                let vni = self.stars[i].vx * nx + self.stars[i].vy * ny;
                if vni > 0.0 {
                    self.stars[i].vx -= 2.0 * vni * nx;
                    self.stars[i].vy -= 2.0 * vni * ny;
                }
                let vnj = -(self.stars[j].vx * nx + self.stars[j].vy * ny);
                if vnj > 0.0 {
                    self.stars[j].vx += 2.0 * vnj * nx;
                    self.stars[j].vy += 2.0 * vnj * ny;
                }
            }
        }
    }
}

pub struct Screensaver {
    pub widget: DrawingArea,
    data: Rc<RefCell<SaverData>>,
}

impl Screensaver {
    pub fn new(target_area: Rc<Cell<crate::MonitorArea>>) -> Self {
        let area = DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        area.set_focusable(true);
        area.set_visible(false);
        area.set_cursor_from_name(Some("none"));

        let data = Rc::new(RefCell::new(SaverData {
            stars: Vec::new(),
            last_w: 0,
            last_h: 0,
            zone: "UTC".into(),
            lang: Lang::Ru,
            armed: false,
            active: false,
            last_tick: Instant::now(),
            minute: -1,
            shift_x: 0,
            shift_y: 0,
            prev_focus: None,
            rng: Rng::new(),
        }));

        {
            let data = data.clone();
            let target_area = target_area;
            area.set_draw_func(move |w, cr, width, height| {
                let wf = width as f64;
                let hf = height as f64;
                cr.set_source_rgb(0x06 as f64 / 255.0, 0x09 as f64 / 255.0, 0x0E as f64 / 255.0);
                cr.rectangle(0.0, 0.0, wf, hf);
                let _ = cr.fill();

                let mut d = data.borrow_mut();
                if d.stars.is_empty() || d.last_w != width || d.last_h != height {
                    d.last_w = width;
                    d.last_h = height;
                    if width > 0 && height > 0 {
                        d.seed(wf, hf);
                    }
                }

                for s in &d.stars {
                    let _ = cr.save();
                    cr.translate(s.x, s.y);
                    cr.rotate(s.rot.to_radians());
                    let sc = s.s / 100.0;
                    cr.scale(sc, sc);
                    // С альфой звезды
                    cr.push_group();
                    draw_orbit_at(cr, 0.0);
                    let _ = cr.pop_group_to_source();
                    let _ = cr.paint_with_alpha(s.al);
                    let _ = cr.restore();
                }

                let (clock_str, date_str, minute) = format_zone_clock(&d.zone, d.lang);
                if minute != d.minute {
                    d.minute = minute;
                    d.shift_x = d.rng.range_i32(-10, 10);
                    d.shift_y = d.rng.range_i32(-8, 8);
                }
                let sx = d.shift_x as f64;
                let sy = d.shift_y as f64;
                drop(d);

                // Отрисовка даты и часов в углу выбранного монитора (Bug 79)
                let a = target_area.get();
                let clock_h = if a.h > 0 { a.h } else { height };
                let pctx = w.pango_context();

                let date_px = (clock_h / 60).max(13);
                let date_layout = pango::Layout::new(&pctx);
                let mut date_desc = pango::FontDescription::from_string("Sora, Onest, Noto Sans");
                date_desc.set_absolute_size((date_px * pango::SCALE) as f64);
                date_layout.set_font_description(Some(&date_desc));
                date_layout.set_text(&date_str);
                let (dw, dh) = date_layout.pixel_size();

                let right_x = if a.w > 0 {
                    (a.x + a.w).min(width) as f64
                } else {
                    wf
                } - 28.0
                    + sx;
                let bottom_y = if a.h > 0 {
                    (a.y + a.h).min(height) as f64
                } else {
                    hf
                } - 22.0
                    + sy;

                cr.set_source_rgb(0x6F as f64 / 255.0, 0x7C as f64 / 255.0, 0x90 as f64 / 255.0);
                cr.move_to(right_x - dw as f64, bottom_y - dh as f64);
                pangocairo_show(&date_layout, cr);

                let clock_px = (clock_h / 14).max(32);
                let clock_layout = pango::Layout::new(&pctx);
                let mut clock_desc =
                    pango::FontDescription::from_string("Sora SemiBold, Onest SemiBold, Noto Sans SemiBold");
                clock_desc.set_weight(pango::Weight::Semibold);
                clock_desc.set_absolute_size((clock_px * pango::SCALE) as f64);
                clock_layout.set_font_description(Some(&clock_desc));
                let attrs = pango::AttrList::new();
                attrs.insert(pango::AttrFontFeatures::new("tnum=1"));
                clock_layout.set_attributes(Some(&attrs));
                clock_layout.set_text(&clock_str);
                let (cw, ch) = clock_layout.pixel_size();

                let lift = dh as f64 + 6.0;
                cr.set_source_rgb(0xCF as f64 / 255.0, 0xD8 as f64 / 255.0, 0xE6 as f64 / 255.0);
                cr.move_to(right_x - cw as f64, bottom_y - lift - ch as f64);
                pangocairo_show(&clock_layout, cr);
            });
        }

        let wake: Rc<dyn Fn()> = {
            let data = data.clone();
            let area = area.clone();
            Rc::new(move || {
                let prev = {
                    let mut d = data.borrow_mut();
                    if !d.active || !d.armed {
                        return;
                    }
                    d.active = false;
                    d.armed = false;
                    d.prev_focus.take()
                };
                area.set_visible(false);
                if let Some(w) = prev {
                    if w.is_visible() {
                        w.grab_focus();
                    }
                }
            })
        };

        {
            let motion = EventControllerMotion::new();
            let wk = wake.clone();
            motion.connect_motion(move |_, _, _| wk());
            area.add_controller(motion);
        }
        {
            let click = GestureClick::new();
            click.set_button(0);
            let wk = wake.clone();
            click.connect_pressed(move |_, _, _, _| wk());
            area.add_controller(click);
        }
        {
            let scr = EventControllerScroll::new(EventControllerScrollFlags::BOTH_AXES);
            let wk = wake.clone();
            scr.connect_scroll(move |_, _, _| {
                wk();
                glib::Propagation::Stop
            });
            area.add_controller(scr);
        }
        {
            let key = EventControllerKey::new();
            let wk = wake;
            key.connect_key_pressed(move |_, _, _, _| {
                wk();
                glib::Propagation::Stop
            });
            area.add_controller(key);
        }

        Self { widget: area, data }
    }

    pub fn start(&self, zone: Option<&str>, lang: Lang, prev_focus: Option<Widget>) {
        let z = match zone {
            Some(s) if !s.is_empty() && Path::new("/usr/share/zoneinfo").join(s).is_file() => {
                s.to_string()
            }
            _ => "UTC".to_string(),
        };
        {
            let mut d = self.data.borrow_mut();
            d.zone = z;
            d.lang = lang;
            d.stars.clear();
            d.armed = false;
            d.active = true;
            d.minute = -1;
            d.last_tick = Instant::now();
            d.prev_focus = prev_focus;
        }
        self.widget.set_visible(true);
        self.widget.grab_focus();

        let data_arm = self.data.clone();
        glib::timeout_add_local_once(Duration::from_millis(WAKE_DELAY_MS), move || {
            let mut d = data_arm.borrow_mut();
            if d.active {
                d.armed = true;
            }
        });

        let data_tick = self.data.clone();
        let area_tick = self.widget.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let mut d = data_tick.borrow_mut();
            if !d.active {
                return glib::ControlFlow::Break;
            }
            let now = Instant::now();
            let dt = (now - d.last_tick).as_secs_f64().min(0.05);
            d.last_tick = now;
            let w = area_tick.width();
            let h = area_tick.height();
            if w > 0 && h > 0 {
                if d.stars.is_empty() || d.last_w != w || d.last_h != h {
                    d.last_w = w;
                    d.last_h = h;
                    d.seed(w as f64, h as f64);
                }
                d.step(dt, w as f64, h as f64);
            }
            drop(d);
            area_tick.queue_draw();
            glib::ControlFlow::Continue
        });
    }
}

/// Рендер Pango Layout в Cairo через встроенный gtk4::pango / glyph path.
fn pangocairo_show(layout: &pango::Layout, cr: &cairo::Context) {
    // В gtk4-rs без отдельного крейта pangocairo используем pango_cairo_show_layout из системной libpangocairo-1.0
    #[link(name = "pangocairo-1.0")]
    unsafe extern "C" {
        fn pango_cairo_show_layout(cr: *mut cairo::ffi::cairo_t, layout: *mut pango::ffi::PangoLayout);
    }
    use glib::translate::ToGlibPtr;
    unsafe {
        pango_cairo_show_layout(cr.to_raw_none(), layout.to_glib_none().0);
    }
}

// ─────────────────────────── Часы и TZif без внешних крейтов ───────────────────────────

const MONTHS_RU: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня",
    "июля", "августа", "сентября", "октября", "ноября", "декабря",
];
const MONTHS_EN: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const DAYS_RU: [&str; 7] = [
    "понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье",
];
const DAYS_EN: [&str; 7] = [
    "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday",
];

/// Читает текущее смещение в секундах из TZif v1/v2 файла `/usr/share/zoneinfo/<zone>`.
fn tz_offset_seconds(zone: &str, unix_sec: i64) -> i64 {
    if zone == "UTC" {
        return 0;
    }
    let path = Path::new("/usr/share/zoneinfo").join(zone);
    let Ok(bytes) = fs::read(path) else {
        return 0;
    };
    parse_tzif_offset(&bytes, unix_sec).unwrap_or(0)
}

fn parse_tzif_offset(b: &[u8], unix_sec: i64) -> Option<i64> {
    if b.len() < 44 || &b[0..4] != b"TZif" {
        return None;
    }
    let ver = b[4];
    let u32_be = |off: usize| -> Option<usize> {
        Some(u32::from_be_bytes(b.get(off..off + 4)?.try_into().ok()?) as usize)
    };
    let i32_be = |off: usize| -> Option<i64> {
        Some(i32::from_be_bytes(b.get(off..off + 4)?.try_into().ok()?) as i64)
    };
    let i64_be = |off: usize| -> Option<i64> {
        Some(i64::from_be_bytes(b.get(off..off + 8)?.try_into().ok()?))
    };

    let tzh_ttisutcnt = u32_be(20)?;
    let tzh_ttisstdcnt = u32_be(24)?;
    let tzh_leapcnt = u32_be(28)?;
    let tzh_timecnt = u32_be(32)?;
    let tzh_typecnt = u32_be(36)?;
    let tzh_charcnt = u32_be(40)?;

    let v1_data_len = tzh_timecnt * 5
        + tzh_typecnt * 6
        + tzh_charcnt
        + tzh_leapcnt * 8
        + tzh_ttisstdcnt
        + tzh_ttisutcnt;
    let v2_hdr = 44 + v1_data_len;

    if (ver == b'2' || ver == b'3') && b.len() >= v2_hdr + 44 && &b[v2_hdr..v2_hdr + 4] == b"TZif" {
        let timecnt = u32_be(v2_hdr + 32)?;
        let typecnt = u32_be(v2_hdr + 36)?;
        if typecnt == 0 {
            return Some(0);
        }
        let times_off = v2_hdr + 44;
        let types_off = times_off + timecnt * 8;
        let ttinfo_off = types_off + timecnt;

        let mut chosen_type = 0usize;
        if timecnt > 0 && unix_sec >= i64_be(times_off)? {
            for i in 0..timecnt {
                let tr_t = i64_be(times_off + i * 8)?;
                if unix_sec >= tr_t {
                    chosen_type = *b.get(types_off + i)? as usize;
                } else {
                    break;
                }
            }
        }
        if chosen_type >= typecnt {
            chosen_type = 0;
        }
        return i32_be(ttinfo_off + chosen_type * 6);
    }

    // Fallback: TZif v1
    if tzh_typecnt == 0 {
        return Some(0);
    }
    let times_off = 44;
    let types_off = times_off + tzh_timecnt * 4;
    let ttinfo_off = types_off + tzh_timecnt;
    let mut chosen_type = 0usize;
    if tzh_timecnt > 0 && unix_sec >= i32_be(times_off)? {
        for i in 0..tzh_timecnt {
            let tr_t = i32_be(times_off + i * 4)?;
            if unix_sec >= tr_t {
                chosen_type = *b.get(types_off + i)? as usize;
            } else {
                break;
            }
        }
    }
    if chosen_type >= tzh_typecnt {
        chosen_type = 0;
    }
    i32_be(ttinfo_off + chosen_type * 6)
}

/// Алгоритм Howard Hinnant civil_from_days: без libc env-мутаций, потокобезопасно.
fn format_zone_clock(zone: &str, lang: Lang) -> (String, String, i32) {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let local = unix + tz_offset_seconds(zone, unix);
    let days = local.div_euclid(86_400);
    let sod = local.rem_euclid(86_400);
    let hour = (sod / 3600) as i32;
    let minute = ((sod % 3600) / 60) as i32;
    let second = (sod % 60) as i32;

    // 1970-01-01 = четверг (индекс 3 при понедельник=0)
    let weekday = (days + 3).rem_euclid(7) as usize;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as usize;
    let year = if month <= 2 { y + 1 } else { y };

    let clock = format!("{hour:02}:{minute:02}:{second:02}");
    let date = match lang {
        Lang::Ru => format!("{}, {} {} {} · {}", DAYS_RU[weekday], day, MONTHS_RU[month - 1], year, zone),
        Lang::En => format!("{}, {} {}, {} · {}", DAYS_EN[weekday], MONTHS_EN[month - 1], day, year, zone),
    };
    (clock, date, minute)
}
