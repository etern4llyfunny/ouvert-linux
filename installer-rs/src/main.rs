mod config_gen;
mod diskmap;
mod i18n;
mod install;
mod logo;
mod pages;
mod pages_rest;
mod partedit;
mod partops;
mod postcheck;
mod repositories;
mod state;
mod sys;
mod widgets;
mod wifi;

use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use gtk4::gdk::{Display, Key};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, EventControllerKey,
    GestureClick, Label, Orientation, Overlay, Stack, StackTransitionType,
};

use i18n::tr;
use logo::{PowerLogo, Screensaver};
use pages::Page;
use state::{InstallState, Lang, PartMode, SharedState};
use widgets::{attach_kb_focus, OverlayHost};

const APP_ID: &str = "org.ouvertlinux.InstallerRs";

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let smoke = args.iter().any(|a| a == "--smoke-test");
    let dump_dir = args
        .windows(2)
        .find(|w| w[0] == "--dump-screenshots")
        .map(|w| w[1].clone());
    let lang = if args.windows(2).any(|w| w[0] == "--lang" && w[1] == "en") {
        Lang::En
    } else {
        Lang::Ru
    };
    let _live_lock = if sys::is_live_root() {
        let lock = std::fs::File::options().write(true).create(true).truncate(false)
            .open("/run/ouvert-installer.lock");
        match lock {
            Ok(file) if file.try_lock().is_ok() => {
                diskmap::release_stale_mnt();
                Some(file)
            }
            _ => {
                eprintln!("ouvert: cannot lock /run/ouvert-installer.lock");
                return glib::ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let flags = if smoke || dump_dir.is_some() {
        gtk4::gio::ApplicationFlags::NON_UNIQUE
    } else {
        gtk4::gio::ApplicationFlags::FLAGS_NONE
    };
    let app = Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();
    let complete = Rc::new(Cell::new(dump_dir.is_none()));
    let dump = dump_dir.map(|dir| (dir, complete.clone()));
    app.connect_activate(move |app| build_ui(app, smoke, dump.clone(), lang));
    let status = app.run_with_args::<&str>(&[]);
    if complete.get() { status } else { glib::ExitCode::FAILURE }
}

fn load_css() {
    let provider = CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = Display::default() {
        // Приоритет выше USER (800), чтобы пользовательский ~/.config/gtk-4.0/gtk.css
        // на хосте (Noctalia/Matugen и т.д.) не перекрашивал попапы и кнопки установщика.
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
}

fn validate_all(s: &InstallState) -> Option<String> {
    if !s.net_ok {
        return Some(tr(s.lang, "err_no_net").into());
    }
    if s.timezone.as_deref().is_none_or(str::is_empty) {
        return Some(tr(s.lang, "err_no_tz").into());
    }
    if s.disk.is_none() {
        return Some(tr(s.lang, "err_no_disk").into());
    }
    if s.profiles.is_empty() {
        return Some(tr(s.lang, "err_no_desktop").into());
    }
    if let Some(err) = pages::validate_part(s) {
        return Some(err);
    }
    pages_rest::validate_user(s)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub area_mm: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorArea {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Выбирает прямоугольник одного монитора внутри окна, если `cage` растянул его на несколько экранов
/// (порт `_place()` из `installer/wizard.py`, Патч 63 / Bug 57).
pub fn pick_target_area(win_w: i32, win_h: i32, monitors: &[MonitorRect]) -> MonitorArea {
    let fallback = MonitorArea {
        x: 0,
        y: 0,
        w: win_w.max(1),
        h: win_h.max(1),
    };
    if monitors.len() <= 1 {
        return fallback;
    }
    let max_w = monitors.iter().map(|m| m.w).max().unwrap_or(0);
    let max_h = monitors.iter().map(|m| m.h).max().unwrap_or(0);
    if win_w <= max_w && win_h <= max_h {
        return fallback;
    }
    let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0);
    // При равенстве берём первый по списку (min_by_key/max_by_key в Rust возвращает последний, поэтому ищем явно).
    let mut best = monitors[0];
    let mut best_key = (best.w as i64 * best.h as i64, best.area_mm);
    for &m in &monitors[1..] {
        let key = (m.w as i64 * m.h as i64, m.area_mm);
        if key > best_key {
            best = m;
            best_key = key;
        }
    }
    MonitorArea {
        x: (best.x - min_x).max(0),
        y: (best.y - min_y).max(0),
        w: best.w.max(1),
        h: best.h.max(1),
    }
}

fn read_display_monitors() -> Vec<MonitorRect> {
    let Some(display) = Display::default() else {
        return Vec::new();
    };
    let list = display.monitors();
    let mut out = Vec::new();
    for i in 0..list.n_items() {
        let Some(obj) = list.item(i) else { continue };
        let Ok(mon) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        let g = mon.geometry();
        out.push(MonitorRect {
            x: g.x(),
            y: g.y(),
            w: g.width(),
            h: g.height(),
            area_mm: mon.width_mm() as i64 * mon.height_mm() as i64,
        });
    }
    out
}

fn build_ui(app: &Application, smoke: bool, dump_dir: Option<(String, Rc<Cell<bool>>)>, lang: Lang) {
    let preview = smoke || dump_dir.is_some();
    load_css();

    let state: SharedState = Rc::new(RefCell::new(InstallState { lang, ..Default::default() }));
    let current = Rc::new(Cell::new(0usize));
    let kb_mode = Rc::new(Cell::new(false));
    let force_close = Rc::new(Cell::new(false));

    // Патч 62: безрамочное окно 920×640; без resizable(false) под киоском cage оно
    // разворачивается на весь экран с фоном .window-bg, а panel остаётся строго по центру.
    let window = ApplicationWindow::builder()
        .application(app)
        .default_width(920)
        .default_height(640)
        .decorated(false)
        .build();
    window.set_size_request(800, 560);
    window.add_css_class("window-bg");

    // Отслеживание Tab/Shift+Tab и кликов мыши на уровне всего окна (Патч 71)
    {
        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let km = kb_mode.clone();
        key_ctrl.connect_key_pressed(move |_, kv, _, _| {
            if matches!(kv, Key::Tab | Key::ISO_Left_Tab) {
                km.set(true);
            }
            glib::Propagation::Proceed
        });
        window.add_controller(key_ctrl);

        let click_ctrl = GestureClick::new();
        click_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        click_ctrl.set_button(0);
        let km2 = kb_mode.clone();
        click_ctrl.connect_pressed(move |_, _, _, _| {
            km2.set(false);
        });
        window.add_controller(click_ctrl);
    }

    // Внешний Overlay: фон на всё окно, панель в пределах ОДНОГО монитора (Патч 63 / Bug 57),
    // диалоги (затемнение на оба экрана, карточка по центру панели) и заставка (часы на том же экране).
    let target_area = Rc::new(Cell::new(MonitorArea {
        x: 0,
        y: 0,
        w: 920,
        h: 640,
    }));

    let root_overlay = Overlay::new();
    root_overlay.set_hexpand(true);
    root_overlay.set_vexpand(true);

    // Невидимый DrawingArea в роли базового ребёнка: даёт точные события resize от композитора.
    let size_probe = gtk4::DrawingArea::new();
    size_probe.set_hexpand(true);
    size_probe.set_vexpand(true);
    size_probe.set_can_target(false);
    root_overlay.set_child(Some(&size_probe));

    let area_box = GtkBox::new(Orientation::Vertical, 0);
    area_box.set_halign(Align::Start);
    area_box.set_valign(Align::Start);
    area_box.set_size_request(800, 560);

    let panel_center = GtkBox::new(Orientation::Vertical, 0);
    panel_center.set_hexpand(true);
    panel_center.set_vexpand(true);
    panel_center.set_halign(Align::Center);
    panel_center.set_valign(Align::Center);

    let panel = GtkBox::new(Orientation::Vertical, 0);
    panel.add_css_class("installer-panel");
    panel.set_size_request(800, 560);
    panel_center.append(&panel);
    area_box.append(&panel_center);

    root_overlay.add_overlay(&area_box);
    root_overlay.set_measure_overlay(&area_box, false);

    let overlay_host = OverlayHost::new(
        root_overlay.clone(),
        panel.clone(),
        kb_mode.clone(),
        target_area.clone(),
    );
    let screensaver = Rc::new(Screensaver::new(target_area.clone()));
    root_overlay.add_overlay(&screensaver.widget);
    root_overlay.set_measure_overlay(&screensaver.widget, false);

    let last_log = Rc::new(RefCell::new((0i32, 0i32, 0usize)));
    let apply_area: Rc<dyn Fn(i32, i32)> = {
        let target_area = target_area.clone();
        let area_box = area_box.clone();
        let panel = panel.clone();
        let overlay_host = overlay_host.clone();
        let screensaver = screensaver.clone();
        let last_log = last_log;
        Rc::new(move |win_w: i32, win_h: i32| {
            if win_w <= 0 || win_h <= 0 {
                return;
            }
            let mons = read_display_monitors();
            let area = pick_target_area(win_w, win_h, &mons);
            target_area.set(area);
            let aw = area.w.min(win_w);
            let ah = area.h.min(win_h);
            area_box.set_margin_start(area.x);
            area_box.set_margin_top(area.y);
            area_box.set_size_request(aw, ah);
            panel.set_size_request(aw.min(920), ah.min(640));
            overlay_host.relayout();
            screensaver.widget.queue_draw();

            if mons.len() > 1 && (area.w != win_w || area.h != win_h) {
                let sig = (win_w, win_h, mons.len());
                let mut prev = last_log.borrow_mut();
                if *prev != sig {
                    *prev = sig;
                    let desc = mons
                        .iter()
                        .map(|m| format!("{}x{}+{}+{}", m.w, m.h, m.x, m.y))
                        .collect::<Vec<_>>()
                        .join(", ");
                    eprintln!(
                        "ouvert: окно {win_w}x{win_h}, экраны [{desc}] -> {}x{}+{}+{}",
                        area.w, area.h, area.x, area.y
                    );
                }
            }
        })
    };

    {
        let aa = apply_area.clone();
        size_probe.connect_resize(move |_, w, h| {
            let aa2 = aa.clone();
            glib::idle_add_local_once(move || aa2(w, h));
        });
    }
    if let Some(display) = Display::default() {
        let aa = apply_area;
        let probe = size_probe;
        display.monitors().connect_items_changed(move |_, _, _, _| {
            let aa2 = aa.clone();
            let p2 = probe.clone();
            glib::idle_add_local_once(move || aa2(p2.width(), p2.height()));
        });
    }

    window.set_child(Some(&root_overlay));

    // Отложенная ссылка на проверку запущенной установки
    let is_installing_slot: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> =
        Rc::new(RefCell::new(None));
    let is_installing: Rc<dyn Fn() -> bool> = {
        let slot = is_installing_slot.clone();
        Rc::new(move || slot.borrow().as_ref().is_some_and(|f| f()))
    };

    // --- Шапка (64px, логотип Орбита без рамок, заголовок, Шаг X / 12) ---
    let header = GtkBox::new(Orientation::Horizontal, 0);
    header.add_css_class("header-bar");

    let on_saver: Rc<dyn Fn()> = {
        let saver = screensaver;
        let st = state.clone();
        let win = window.clone();
        Rc::new(move || {
            let (tz, lang) = {
                let s = st.borrow();
                (s.timezone.clone(), s.lang)
            };
            let prev = gtk4::prelude::RootExt::focus(&win);
            saver.start(tz.as_deref(), lang, prev);
        })
    };

    let make_power_cb = |cmd: &'static str| -> Rc<dyn Fn()> {
        let is_inst = is_installing.clone();
        let ov = overlay_host.clone();
        let st = state.clone();
        Rc::new(move || {
            if preview || !sys::is_live_root() {
                let lang = st.borrow().lang;
                ov.say("Ouvert Linux", tr(lang, "not_live"), tr(lang, "ok"));
                return;
            }
            if is_inst() {
                let lang = st.borrow().lang;
                ov.confirm(
                    "Ouvert Linux",
                    tr(lang, "power_busy"),
                    tr(lang, "power_anyway"),
                    tr(lang, "pe_cancel"),
                    true,
                    move |yes| {
                        if yes {
                            let _ = Command::new("systemctl").arg(cmd).spawn();
                        }
                    },
                );
            } else {
                let _ = Command::new("systemctl").arg(cmd).spawn();
            }
        })
    };

    let power_logo = Rc::new(PowerLogo::new(
        on_saver,
        make_power_cb("reboot"),
        make_power_cb("poweroff"),
        kb_mode.clone(),
    ));
    power_logo.widget.set_valign(Align::Center);

    let header_title = Label::new(None);
    header_title.add_css_class("header-title");
    header_title.set_margin_start(10);
    header_title.set_valign(Align::Center);

    let h_spacer = GtkBox::new(Orientation::Horizontal, 0);
    h_spacer.set_hexpand(true);

    let step_label = Label::new(None);
    step_label.add_css_class("step-label");
    step_label.set_valign(Align::Center);

    header.append(&power_logo.widget);
    header.append(&header_title);
    header.append(&h_spacer);
    header.append(&step_label);

    // --- Стек из 12 страниц ---
    let stack = Stack::new();
    stack.set_vexpand(true);
    stack.set_vhomogeneous(false);
    stack.set_hhomogeneous(false);
    stack.set_transition_type(StackTransitionType::None);

    // --- Нижняя навигация (поля 36, 12, 36, 20 как в wizard.py) ---
    let nav = GtkBox::new(Orientation::Horizontal, 12);
    nav.set_margin_start(36);
    nav.set_margin_end(36);
    nav.set_margin_top(12);
    nav.set_margin_bottom(20);

    let btn_back = Button::new();
    attach_kb_focus(&btn_back, &kb_mode);
    let nav_spacer = GtkBox::new(Orientation::Horizontal, 0);
    nav_spacer.set_hexpand(true);
    let btn_next = Button::new();
    btn_next.add_css_class("primary-btn");
    attach_kb_focus(&btn_next, &kb_mode);

    nav.append(&btn_back);
    nav.append(&nav_spacer);
    nav.append(&btn_next);

    panel.append(&header);
    panel.append(&stack);
    panel.append(&nav);

    // Сборка всех 12 страниц
    let retranslate_slot: Rc<RefCell<Option<Rc<dyn Fn(Lang)>>>> = Rc::new(RefCell::new(None));
    let retranslate_cb = {
        let slot = retranslate_slot.clone();
        Rc::new(move |lang: Lang| {
            if let Some(ref f) = *slot.borrow() {
                f(lang);
            }
        })
    };

    let progress_handle = pages_rest::build_progress(state.clone(), &kb_mode);
    *is_installing_slot.borrow_mut() = Some(progress_handle.is_running.clone());
    let start_install_fn = progress_handle.start_install.clone();
    let progress_log = progress_handle.log_view.clone();

    let all_pages: Rc<Vec<Page>> = Rc::new(vec![
        pages::build_welcome(state.clone(), &kb_mode, retranslate_cb),
        pages::build_network(state.clone(), &kb_mode),
        pages::build_region(state.clone(), &kb_mode),
        pages::build_disk(state.clone(), &kb_mode),
        pages::build_partitioning(state.clone(), &kb_mode, overlay_host.clone()),
        pages_rest::build_user(state.clone()),
        pages_rest::build_desktop(state.clone(), overlay_host.clone()),
        pages_rest::build_gfx(state.clone()),
        pages_rest::build_software(state.clone()),
        pages_rest::build_advanced(state.clone(), &kb_mode),
        pages_rest::build_summary(state.clone()),
        progress_handle.page,
    ]);

    for (i, p) in all_pages.iter().enumerate() {
        stack.add_named(&p.root, Some(&format!("p{i}")));
    }
    let total = all_pages.len();
    let summary_idx = total - 2;
    let progress_idx = total - 1;

    let update_nav: Rc<dyn Fn()> = {
        let state = state.clone();
        let current = current.clone();
        let btn_back = btn_back.clone();
        let btn_next = btn_next.clone();
        let step_label = step_label.clone();
        Rc::new(move || {
            let i = current.get();
            let lang = state.borrow().lang;
            btn_back.set_sensitive(i > 0);
            btn_back.set_label(tr(lang, "back"));
            btn_next.set_label(tr(lang, if i == summary_idx { "install" } else { "next" }));
            step_label.set_text(&format!("{} {} / {}", tr(lang, "step"), i + 1, total));
        })
    };

    let retranslate_all: Rc<dyn Fn(Lang)> = {
        let window = window.clone();
        let header_title = header_title.clone();
        let power_logo = power_logo.clone();
        let all_pages = all_pages.clone();
        let update_nav = update_nav.clone();
        Rc::new(move |lang: Lang| {
            window.set_title(Some(tr(lang, "app_title")));
            header_title.set_text(tr(lang, "app_title"));
            power_logo.retranslate(lang);
            for p in all_pages.iter() {
                (p.retranslate)(lang);
            }
            update_nav();
        })
    };
    *retranslate_slot.borrow_mut() = Some(retranslate_all.clone());

    // Запуск установки со страницы «Сводка» (Патч 78: подтверждение стирания/форматирования)
    let launch_install: Rc<dyn Fn()> = {
        let state = state.clone();
        let overlay_host = overlay_host.clone();
        let current = current.clone();
        let stack = stack.clone();
        let btn_back = btn_back.clone();
        let btn_next = btn_next.clone();
        let nav = nav.clone();
        let update_nav = update_nav.clone();
        Rc::new(move || {
            let lang = state.borrow().lang;
            if let Some(err) = validate_all(&state.borrow()) {
                overlay_host.say("Ouvert Linux", &err, tr(lang, "ok"));
                return;
            }
            if preview || !sys::is_live_root() {
                overlay_host.say("Ouvert Linux", tr(lang, "not_live"), tr(lang, "ok"));
                return;
            }

            let confirm_prompt: Option<(String, &'static str)> = {
                let s = state.borrow();
                if s.part_mode == PartMode::Manual {
                    let fmt_paths: Vec<String> = s
                        .manual_parts
                        .iter()
                        .filter(|p| p.mountpoint.is_some() && p.format)
                        .map(|p| p.path.clone())
                        .collect();
                    if fmt_paths.is_empty() {
                        Some((tr(lang, "manual_confirm").to_string(), "install"))
                    } else {
                        let joined = fmt_paths.join(", ");
                        let txt = match lang {
                            Lang::Ru => format!(
                                "Будут отформатированы: {joined}. Данные на этих разделах пропадут без возможности восстановления. Продолжить?"
                            ),
                            Lang::En => format!(
                                "These partitions will be formatted: {joined}. Their data will be lost for good. Continue?"
                            ),
                        };
                        Some((txt, "fmt_yes"))
                    }
                } else {
                    let target = s.disk_desc()
                        .unwrap_or_default();
                    let txt = match lang {
                        Lang::Ru => format!(
                            "Всё содержимое диска {target} будет стёрто без возможности восстановления. Продолжить?"
                        ),
                        Lang::En => format!(
                            "Everything on {target} will be erased and cannot be recovered. Continue?"
                        ),
                    };
                    Some((txt, "wipe_yes"))
                }
            };

            let proceed = {
                let plan = state.borrow().clone();
                let ov = overlay_host.clone();
                let current = current.clone();
                let stack = stack.clone();
                let progress_log = progress_log.clone();
                let btn_back = btn_back.clone();
                let btn_next = btn_next.clone();
                let nav = nav.clone();
                let update_nav = update_nav.clone();
                let start_install_fn = start_install_fn.clone();
                move || {
                    let session = match install::Installation::prepare(plan) {
                        Ok(session) => session,
                        Err(e) => {
                            ov.say("Ouvert Linux", &e, tr(lang, "ok"));
                            return;
                        }
                    };
                    current.set(progress_idx);
                    stack.set_visible_child_name(&format!("p{progress_idx}"));
                    progress_log.grab_focus();
                    btn_back.set_visible(false);
                    btn_next.set_visible(false);
                    nav.set_visible(false);
                    update_nav();
                    start_install_fn(session);
                }
            };

            match confirm_prompt {
                None => proceed(),
                Some((ask_txt, yes_key)) => {
                    overlay_host.confirm(
                        "Ouvert Linux",
                        &ask_txt,
                        tr(lang, yes_key),
                        tr(lang, "pe_cancel"),
                        true,
                        move |yes| {
                            if yes {
                                proceed();
                            }
                        },
                    );
                }
            }
        })
    };

    let go: Rc<dyn Fn(isize)> = {
        let state = state.clone();
        let current = current.clone();
        let stack = stack.clone();
        let all_pages = all_pages.clone();
        let overlay_host = overlay_host.clone();
        let update_nav = update_nav.clone();
        let launch_install = launch_install;
        Rc::new(move |delta: isize| {
            let i = current.get();
            if i == progress_idx {
                return;
            }
            if delta > 0 {
                let err = {
                    let s = state.borrow();
                    (all_pages[i].validate)(&s)
                };
                if let Some(msg) = err {
                    let lang = state.borrow().lang;
                    overlay_host.say("Ouvert Linux", &msg, tr(lang, "ok"));
                    return;
                }
                if i == summary_idx {
                    launch_install();
                    return;
                }
            }
            let next = (i as isize + delta).clamp(0, (total - 1) as isize) as usize;
            current.set(next);
            stack.set_visible_child_name(&format!("p{next}"));
            (all_pages[next].on_enter)();
            update_nav();
        })
    };

    {
        let gb = go.clone();
        btn_back.connect_clicked(move |_| gb(-1));
    }
    {
        let gn = go;
        btn_next.connect_clicked(move |_| gn(1));
    }

    // Патч 62: перехват Alt+F4 / запроса на закрытие окна
    {
        let st = state;
        let ov = overlay_host;
        let cur = current.clone();
        let fc = force_close.clone();
        window.connect_close_request(move |win| {
            if fc.get() {
                return glib::Propagation::Proceed;
            }
            if is_installing() {
                let lang = st.borrow().lang;
                ov.say("Ouvert Linux", tr(lang, "close_busy"), tr(lang, "ok"));
                return glib::Propagation::Stop;
            }
            if cur.get() == progress_idx {
                return glib::Propagation::Proceed;
            }
            let lang = st.borrow().lang;
            let fc2 = fc.clone();
            let win2 = win.clone();
            ov.confirm(
                "Ouvert Linux",
                tr(lang, "close_ask"),
                tr(lang, "close_yes"),
                tr(lang, "pe_cancel"),
                false,
                move |yes| {
                    if yes {
                        fc2.set(true);
                        win2.close();
                    }
                },
            );
            glib::Propagation::Stop
        });
    }

    retranslate_all(lang);
    window.present();
    // Патч 73.4: начальный фокус на «Далее», чтобы Enter на 1-м шаге не открывал меню логотипа
    btn_next.grab_focus();

    if let Some((dir, complete)) = dump_dir {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("dump: {dir}: {e}");
            force_close.set(true);
            app.quit();
            return;
        }
        let win_c = window.clone();
        let stack_c = stack.clone();
        let pages_c = all_pages.clone();
        let cur_c = current.clone();
        let upd_c = update_nav.clone();
        let fc = force_close.clone();
        let app_c = app.clone();
        let step = Rc::new(Cell::new(0usize));
        let retries = Rc::new(Cell::new(0usize));
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let s = step.get();
            let count = pages_c.len();
            // GTK может показать popover до первой разметки (размер ещё 0×0).
            // Не закрываем его и не переходим дальше до сохранения кадра.
            let saved = if s == 0 {
                true
            } else if s <= count {
                save_widget_png(&win_c, &format!("{dir}/page_{:02}.png", s - 1))
            } else {
                let (idx, name) = if s == count + 1 { (4, "fs") } else { (0, "lang") };
                let popup = find_first_combo_btn(pages_c[idx].root.upcast_ref())
                    .and_then(|cb| find_first_popover(cb.upcast_ref()));
                popup.is_some_and(|pop| {
                    if pop.width() < 2 || pop.height() < 2
                        || !save_widget_png(&pop, &format!("{dir}/{name}_popup.png"))
                    {
                        return false;
                    }
                    pop.popdown();
                    true
                })
            };
            if !saved {
                if retries.get() < 10 {
                    retries.set(retries.get() + 1);
                    return glib::ControlFlow::Continue;
                }
                eprintln!("dump: failed to capture frame {s}");
            }
            if !saved || s == count + 2 {
                complete.set(saved);
                fc.set(true);
                app_c.quit();
                return glib::ControlFlow::Break;
            }
            retries.set(0);
            let idx = if s < count { s } else if s == count { 4 } else { 0 };
            cur_c.set(idx);
            stack_c.set_visible_child_name(&format!("p{idx}"));
            if matches!(s, 3 | 4 | 8 | 10) {
                (pages_c[idx].on_enter)();
            }
            upd_c();
            if s >= count && let Some(cb) = find_first_combo_btn(pages_c[idx].root.upcast_ref()) {
                cb.emit_clicked();
            }
            step.set(s + 1);
            glib::ControlFlow::Continue
        });
    } else if smoke {
        let fc = force_close;
        let app_c = app.clone();
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            fc.set(true);
            app_c.quit();
        });
    }
}

fn save_widget_png(widget: &impl IsA<gtk4::Widget>, path: &str) -> bool {
    let w_ref = widget.as_ref();
    let paintable = gtk4::WidgetPaintable::new(Some(w_ref));
    let w = w_ref.width().max(1);
    let h = w_ref.height().max(1);
    let snap = gtk4::Snapshot::new();
    paintable.snapshot(&snap, w as f64, h as f64);
    let Some(node) = snap.to_node() else {
        eprintln!("dump: empty snapshot for {path} ({w}x{h})");
        return false;
    };
    let Some(native) = w_ref.native() else {
        eprintln!("dump: no native surface for {path}");
        return false;
    };
    let Some(renderer) = native.renderer() else {
        eprintln!("dump: no renderer for {path}");
        return false;
    };
    let tex = renderer.render_texture(&node, None);
    if let Err(e) = tex.save_to_png(path) {
        eprintln!("dump: failed to save {path}: {e}");
        return false;
    }
    true
}

fn find_first_combo_btn(root: &gtk4::Widget) -> Option<Button> {
    if root.has_css_class("combo-btn") {
        if let Ok(b) = root.clone().downcast::<Button>() {
            return Some(b);
        }
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_first_combo_btn(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn find_first_popover(root: &gtk4::Widget) -> Option<gtk4::Popover> {
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Ok(p) = c.clone().downcast::<gtk4::Popover>() {
            return Some(p);
        }
        if let Some(found) = find_first_popover(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_target_area_keeps_panel_on_single_monitor() {
        let single = [MonitorRect { x: 0, y: 0, w: 1920, h: 1080, area_mm: 0 }];
        assert_eq!(
            pick_target_area(920, 640, &single),
            MonitorArea { x: 0, y: 0, w: 920, h: 640 }
        );

        let dual_same = [
            MonitorRect { x: 0, y: 0, w: 1920, h: 1080, area_mm: 100 },
            MonitorRect { x: 1920, y: 0, w: 1920, h: 1080, area_mm: 100 },
        ];
        assert_eq!(
            pick_target_area(3840, 1080, &dual_same),
            MonitorArea { x: 0, y: 0, w: 1920, h: 1080 }
        );

        // Отрицательная координата левого монитора и больший правый монитор
        let dual_mixed = [
            MonitorRect { x: -1920, y: 0, w: 1920, h: 1080, area_mm: 100 },
            MonitorRect { x: 0, y: 0, w: 2560, h: 1440, area_mm: 200 },
        ];
        assert_eq!(
            pick_target_area(4480, 1440, &dual_mixed),
            MonitorArea { x: 1920, y: 0, w: 2560, h: 1440 }
        );
    }

    #[test]
    fn default_timezone_is_empty() {
        let s = InstallState::default();
        assert!(s.timezone.is_none());
    }

    #[test]
    fn kde_plasma_removed_from_desktops() {
        assert!(!state::DESKTOP_ENVIRONMENTS
            .iter()
            .any(|(disp, prof, _)| *disp == "KDE Plasma" || *prof == "KDE Plasma"));
    }

    #[test]
    fn size_parser_supports_cyrillic_and_latin() {
        assert_eq!(partops::parse_size("512M"), Some(512 * 1024 * 1024));
        assert_eq!(partops::parse_size("40G"), Some(40 * 1024 * 1024 * 1024));
        assert_eq!(partops::parse_size("1,5 ГиБ"), Some((1.5 * 1024_f64.powi(3)) as u64));
        assert_eq!(partops::parse_size("2048"), Some(2048 * 1024 * 1024));
    }

    #[test]
    fn parted_parser_and_protection_rules() {
        let sample = "\
BYT;
/dev/nvme0n1:512110190592B:nvme:512:512:gpt:Samsung SSD:;
1:17408B:1048575B:1031168B:free:;
1:1048576B:105906175B:104857600B:fat32:EFI system partition:boot, esp;
2:105906176B:122683391B:16777216B::Microsoft reserved partition:msftres;
3:122683392B:300000000000B:299877316609B:ntfs:Basic data partition:msftdata;
4:300000000001B:512110173695B:212110173695B:free:;
";
        let m = diskmap::parse_parted(sample);
        assert_eq!(m.disk.as_ref().unwrap().table, "gpt");
        let vis = diskmap::visible_items(&m);
        // Первый зазор 1 МиБ (< 2 МиБ) отсекается, остаётся 3 раздела + большой free блок
        assert_eq!(vis.len(), 4);
        assert_eq!(vis[0].path.as_deref(), Some("/dev/nvme0n1p1"));

        let ctx = diskmap::build_context(&m, |dev| Some(dev == "/dev/nvme0n1p1"));
        assert!(!diskmap::can_format(&vis[0], &ctx).0); // Загрузчик Windows
        assert!(!diskmap::can_format(&vis[1], &ctx).0); // MSR
        assert!(diskmap::can_format(&vis[2], &ctx).0); // NTFS данные можно форматировать с подтверждением
    }

    #[test]
    fn config_gen_produces_valid_archinstall_4_4_json() {
        let mut s = InstallState::default();
        s.disk = Some(state::DiskInfo {
            path: "/dev/vda".into(), size_bytes: 64 * 1024 * 1024 * 1024,
            model: "QEMU".into(), removable: false, sequence: 1, sector_size: 512,
        });
        s.timezone = Some("Europe/Berlin".into());
        s.username = "tester".into();
        s.password = "secret".into();
        let cfg = config_gen::build_config(&s);
        assert_eq!(cfg["version"], "4.4");
        assert_eq!(cfg["timezone"], "Europe/Berlin");
        assert_eq!(cfg["bootloader_config"]["removable"], false);
        let cmds = cfg["custom_commands"].as_array().unwrap();
        assert!(cmds.iter().any(|c| c.as_str().unwrap().contains("XKBLAYOUT=us,ru")));
        assert!(cmds.iter().any(|c| c.as_str().unwrap().contains("KEYMAP=us")));
        assert!(cmds.iter().any(|c| c.as_str().unwrap().contains("pacman -Sy --config")));
        assert!(!cmds.iter().any(|c| c.as_str().unwrap().contains("pacman -Sy || true")));
    }

    #[test]
    fn nvidia_packages_and_detection() {
        let mut s = InstallState::default();
        s.gfx = config_gen::NVIDIA_OPEN_GFX.into();
        let pkgs = config_gen::build_packages(&s);
        assert!(pkgs.contains(&"cachyos-rate-mirrors".to_string()));
        assert!(pkgs.contains(&"nvidia-utils".to_string()));
        assert!(pkgs.contains(&"lib32-nvidia-utils".to_string()));

        s.repos.clear();
        let pkgs_noml = config_gen::build_packages(&s);
        assert!(pkgs_noml.contains(&"nvidia-utils".to_string()));
        assert!(!pkgs_noml.contains(&"lib32-nvidia-utils".to_string()));

        let base = std::env::temp_dir().join(format!("ouvert-pci-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dev = base.join("0000:01:00.0");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("vendor"), "0x10de\n").unwrap();
        std::fs::write(dev.join("class"), "0x030000\n").unwrap();
        assert!(sys::has_nvidia_gpu_in(&base));
        std::fs::write(dev.join("vendor"), "0x1002\n").unwrap();
        assert!(!sys::has_nvidia_gpu_in(&base));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn grub_top_level_lightdm_and_starship_tty() {
        let mut s = InstallState::default();
        s.kernel = "cachyos-bore+lts".into();
        s.profiles = vec!["Plume".into(), "Hyprland".into()];
        let cmds = config_gen::build_custom_commands(&s);
        let joined = cmds.join("\n");
        assert!(joined.contains("set_grub_var GRUB_TOP_LEVEL '\"/boot/vmlinuz-linux-cachyos-bore\"'"));
        assert!(joined.contains("sed -i \"s|^#${k}=.*|${k}=${v}|\" /etc/default/grub"));
        assert!(joined.contains("user-session=plume"));
        assert!(joined.contains("starship-tty.toml"));
        assert!(joined.contains("success_symbol = \"[>](bold green)\""));

        let mut single = InstallState::default();
        single.kernel = "cachyos-bore".into();
        single.profiles = vec!["Plume".into()];
        let single_joined = config_gen::build_custom_commands(&single).join("\n");
        assert!(single_joined.contains("set_grub_var GRUB_TOP_LEVEL '\"/boot/vmlinuz-linux-cachyos-bore\"'"));
        assert!(!single_joined.contains("user-session=plume"));
    }

    #[test]
    fn primary_kernel_is_pinned_for_every_installation() {
        for &(key, _, packages) in state::KERNEL_CHOICES {
            let s = InstallState { kernel: key.into(), ..InstallState::default() };
            let cfg = config_gen::build_config(&s);
            assert_eq!(cfg["kernels"], serde_json::json!(packages));
            let commands = config_gen::build_custom_commands(&s).join("\n");
            let before_generate = commands.split_once("grub-mkconfig -o /boot/grub/grub.cfg").unwrap().0;
            let pin = format!("set_grub_var GRUB_TOP_LEVEL '\"/boot/vmlinuz-{}\"'", packages[0]);
            assert!(before_generate.lines().any(|l| l == pin));
            assert!(before_generate.contains("set_grub_var GRUB_DEFAULT 0\n"));
            assert!(before_generate.contains("grub-editenv /boot/grub/grubenv unset next_entry"));
            assert!(config_gen::build_packages(&s).iter().any(|p| p == "dosfstools"));
        }
    }

    #[test]
    fn rebrand_arch_preserves_ntp_notice() {
        let ntp = "Activating systemd-timesyncd for time synchronization using Arch Linux and ntp.org NTP servers";
        assert_eq!(pages_rest::rebrand_arch(ntp), ntp);
        assert_eq!(
            pages_rest::rebrand_arch("Welcome to Arch Linux!"),
            "Welcome to Ouvert Linux!"
        );
    }

    #[test]
    fn no_desktop_uses_minimal_profile_without_nvidia_or_greeter() {
        let s = InstallState {
            profiles: vec![state::NO_DESKTOP_PROFILE.into()],
            gfx: config_gen::NVIDIA_OPEN_GFX.into(),
            ..InstallState::default()
        };
        assert!(s.no_desktop());
        assert!(s.archinstall_profiles().is_empty());
        let cfg = config_gen::build_config(&s);
        assert_eq!(cfg["profile_config"]["profile"]["main"], "Minimal");
        assert!(cfg["profile_config"]["greeter"].is_null());
        assert!(cfg["profile_config"]["gfx_driver"].is_null());
        let pkgs = config_gen::build_packages(&s);
        assert!(!pkgs.iter().any(|p| p == "nvidia-utils" || p == "lib32-nvidia-utils"));
    }
}
