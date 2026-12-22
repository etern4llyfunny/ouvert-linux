use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, CheckButton, Grid, Label, Orientation, PasswordEntry,
    PolicyType, ScrolledWindow, SpinButton,
};

use crate::config_gen;
use crate::diskmap;
use crate::i18n::tr;
use crate::partedit;
use crate::state::{
    InstallState, Lang, ManualPart, PartMode, SharedState, FILESYSTEMS, KB_TOGGLES,
    MANUAL_FILESYSTEMS, MOUNTPOINTS, PRIMARY_KB_LAYOUTS,
};
use crate::sys;
use crate::widgets::{attach_kb_focus, Combo, OverlayHost, TitledGroupBox};

pub struct Page {
    pub root: GtkBox,
    pub retranslate: Rc<dyn Fn(Lang)>,
    pub on_enter: Rc<dyn Fn()>,
    pub validate: Rc<dyn Fn(&InstallState) -> Option<String>>,
}

pub fn page_shell() -> (GtkBox, Label, GtkBox) {
    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(28);
    root.set_margin_bottom(20);
    root.set_margin_start(36);
    root.set_margin_end(36);

    let title = Label::new(None);
    title.set_halign(Align::Start);
    title.add_css_class("page-title");

    let body = GtkBox::new(Orientation::Vertical, 10);
    body.set_vexpand(true);

    root.append(&title);
    root.append(&body);
    (root, title, body)
}

pub fn form_label() -> Label {
    let l = Label::new(None);
    l.set_halign(Align::Start);
    l.set_xalign(0.0);
    l
}

// ─────────────────────────── 1. WelcomePage ───────────────────────────

pub fn build_welcome(
    state: SharedState,
    kb_mode: &Rc<Cell<bool>>,
    on_lang_changed: Rc<dyn Fn(Lang)>,
) -> Page {
    let (root, title, body) = page_shell();

    let text = Label::new(None);
    text.set_halign(Align::Start);
    text.set_xalign(0.0);
    text.set_wrap(true);

    let lang_combo = Combo::new(240, kb_mode);
    lang_combo.button.set_halign(Align::Start);
    lang_combo.set_items(vec![
        ("ru".into(), "Русский".into()),
        ("en".into(), "English".into()),
    ]);
    lang_combo.set_selected_index(Some(0), false);

    let st = state;
    lang_combo.connect_changed(move |_, data| {
        let lang = if data.as_deref() == Some("en") {
            Lang::En
        } else {
            Lang::Ru
        };
        st.borrow_mut().lang = lang;
        on_lang_changed(lang);
    });

    body.append(&text);
    body.append(&lang_combo.button);

    let retranslate = Rc::new(move |lang: Lang| {
        let _ = &lang_combo; // удерживаем Rc<Combo> живым, иначе Weak в click-обработчике умрёт
        title.set_text(tr(lang, "welcome_title"));
        text.set_text(tr(lang, "welcome_text"));
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(|_| None),
    }
}

// ─────────────────────────── 2. NetworkPage ───────────────────────────

const NET_PROBES: &[&str] = &[
    "https://archlinux.org",
    "https://archlinux.org",
    "https://geo.mirror.pkgbuild.com",
    "https://github.com",
];

pub fn build_network(state: SharedState, kb_mode: &Rc<Cell<bool>>) -> Page {
    let (root, title, body) = page_shell();

    let type_lbl = form_label();
    let rb_wired = CheckButton::with_label("");
    let rb_wifi = CheckButton::with_label("");
    rb_wifi.set_group(Some(&rb_wired));
    let iwctl_avail = sys::has_iwctl();
    if !iwctl_avail {
        rb_wifi.set_sensitive(false);
    }

    let check_btn = Button::new();
    attach_kb_focus(&check_btn, kb_mode);

    let top = GtkBox::new(Orientation::Horizontal, 20);
    top.append(&rb_wired);
    top.append(&rb_wifi);
    let sp = GtkBox::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    top.append(&sp);
    top.append(&check_btn);

    // Блок Wi-Fi (iwctl)
    let wifi_grid = Grid::new();
    wifi_grid.set_column_spacing(16);
    wifi_grid.set_row_spacing(10);
    wifi_grid.set_visible(false);

    let l_iface = form_label();
    let l_ssid = form_label();
    let l_pass = form_label();

    let dev_combo = Combo::new(220, kb_mode);
    dev_combo.button.set_halign(Align::Start);

    let net_combo = Combo::new(220, kb_mode);
    net_combo.button.set_hexpand(true);
    let scan_btn = Button::new();
    attach_kb_focus(&scan_btn, kb_mode);
    let ssid_row = GtkBox::new(Orientation::Horizontal, 8);
    ssid_row.append(&net_combo.button);
    ssid_row.append(&scan_btn);

    let pass_edit = PasswordEntry::new();
    pass_edit.set_size_request(220, -1);
    pass_edit.set_halign(Align::Start);

    let connect_btn = Button::new();
    connect_btn.set_halign(Align::Start);
    attach_kb_focus(&connect_btn, kb_mode);

    wifi_grid.attach(&l_iface, 0, 0, 1, 1);
    wifi_grid.attach(&dev_combo.button, 1, 0, 1, 1);
    wifi_grid.attach(&l_ssid, 0, 1, 1, 1);
    wifi_grid.attach(&ssid_row, 1, 1, 1, 1);
    wifi_grid.attach(&l_pass, 0, 2, 1, 1);
    wifi_grid.attach(&pass_edit, 1, 2, 1, 1);
    wifi_grid.attach(&connect_btn, 1, 3, 1, 1);

    let status = Label::new(None);
    status.set_halign(Align::Start);
    status.set_xalign(0.0);
    status.set_wrap(true);

    let set_status = {
        let status = status.clone();
        Rc::new(move |txt: &str, ok: Option<bool>| {
            for c in ["blue-status", "warning-text", "muted"] {
                status.remove_css_class(c);
            }
            match ok {
                Some(true) => status.add_css_class("blue-status"),
                Some(false) => status.add_css_class("warning-text"),
                None => status.add_css_class("muted"),
            }
            status.set_text(txt);
        })
    };

    let busy = Rc::new(Cell::new(false));
    let run_check: Rc<dyn Fn()> = {
        let state = state.clone();
        let busy = busy.clone();
        let set_status = set_status.clone();
        let rb_wifi_r = rb_wifi.clone();
        let dev_combo_r = dev_combo.clone();
        Rc::new(move || {
            if busy.get() {
                return;
            }
            busy.set(true);
            let lang = state.borrow().lang;
            set_status(tr(lang, "net_checking"), None);

            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let mut ok = false;
                for (i, url) in NET_PROBES.iter().enumerate() {
                    if sys::probe_url(url) {
                        ok = true;
                        break;
                    }
                    if i + 1 < NET_PROBES.len() {
                        thread::sleep(Duration::from_millis(400));
                    }
                }
                let _ = tx.send(ok);
            });

            let state_c = state.clone();
            let busy_c = busy.clone();
            let set_status_c = set_status.clone();
            let rb_wifi_c = rb_wifi_r.clone();
            let dev_combo_c = dev_combo_r.clone();
            glib::timeout_add_local(Duration::from_millis(60), move || match rx.try_recv() {
                Ok(ok) => {
                    busy_c.set(false);
                    state_c.borrow_mut().net_ok = ok;
                    let lang = state_c.borrow().lang;
                    let no_wifi_iface = rb_wifi_c.is_active() && dev_combo_c.selected_data().is_none();
                    let key = if no_wifi_iface {
                        if ok { "net_ok_via_other" } else { "net_no_iface" }
                    } else if ok {
                        "net_ok_msg"
                    } else {
                        "net_fail"
                    };
                    set_status_c(tr(lang, key), Some(ok));
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    busy_c.set(false);
                    glib::ControlFlow::Break
                }
            });
        })
    };

    let fill_devices: Rc<dyn Fn()> = {
        let dev_combo = dev_combo.clone();
        let state = state.clone();
        let set_status = set_status.clone();
        let rb_wifi_f = rb_wifi.clone();
        Rc::new(move || {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(sys::iwctl_devices());
            });
            let dc = dev_combo.clone();
            let st = state.clone();
            let ss = set_status.clone();
            let rb_wifi_c = rb_wifi_f.clone();
            glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
                Ok(devs) => {
                    if !rb_wifi_c.is_active() {
                        return glib::ControlFlow::Break;
                    }
                    if devs.is_empty() {
                        dc.set_items(Vec::new());
                        let l = st.borrow().lang;
                        ss(tr(l, "net_no_iface"), Some(false));
                    } else {
                        let items: Vec<(String, String)> =
                            devs.into_iter().map(|d| (d.clone(), d)).collect();
                        dc.set_items(items);
                        dc.set_selected_index(Some(0), false);
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        })
    };

    {
        let wg = wifi_grid.clone();
        let rc = run_check.clone();
        let fd = fill_devices;
        rb_wired.connect_toggled(move |b| {
            let wired = b.is_active();
            wg.set_visible(!wired);
            if wired {
                rc();
            } else {
                fd();
            }
        });
    }

    {
        let rc = run_check.clone();
        check_btn.connect_clicked(move |_| rc());
    }

    // Сканирование Wi-Fi
    {
        let dc = dev_combo.clone();
        let nc = net_combo.clone();
        let st = state.clone();
        let ss = set_status.clone();
        scan_btn.connect_clicked(move |_| {
            let Some(dev) = dc.selected_data() else {
                let l = st.borrow().lang;
                ss(tr(l, "net_no_iface"), Some(false));
                return;
            };
            let l = st.borrow().lang;
            ss(tr(l, "net_checking"), None);
            let dev_scan = dev.clone();
            thread::spawn(move || sys::iwctl_scan(&dev_scan));

            let nc2 = nc.clone();
            let ss2 = ss.clone();
            glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                let (tx, rx) = mpsc::channel();
                thread::spawn(move || {
                    let _ = tx.send(sys::iwctl_networks(&dev));
                });
                let nc3 = nc2.clone();
                let ss3 = ss2.clone();
                glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
                    Ok(nets) => {
                        let has = !nets.is_empty();
                        let items: Vec<(String, String)> =
                            nets.into_iter().map(|n| (n.clone(), n)).collect();
                        nc3.set_items(items);
                        if has {
                            nc3.set_selected_index(Some(0), false);
                        }
                        ss3("", None);
                        glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                });
            });
        });
    }

    // Подключение к Wi-Fi
    {
        let dc = dev_combo;
        let nc = net_combo;
        let pe = pass_edit.clone();
        let st = state.clone();
        let ss = set_status;
        let rc = run_check.clone();
        connect_btn.connect_clicked(move |_| {
            let (Some(dev), Some(ssid)) = (dc.selected_data(), nc.selected_data()) else {
                return;
            };
            let l = st.borrow().lang;
            ss(tr(l, "net_connecting"), None);
            let pw = pe.text().to_string();
            thread::spawn(move || {
                let mut cmd = std::process::Command::new("iwctl");
                if !pw.is_empty() {
                    cmd.args(["--passphrase", &pw]);
                }
                let _ = cmd.args(["station", &dev, "connect", &ssid]).status();
            });
            let rc2 = rc.clone();
            glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                rc2();
            });
        });
    }

    body.append(&type_lbl);
    body.append(&top);
    body.append(&wifi_grid);
    body.append(&status);

    let rb_wired_enter = rb_wired.clone();
    let rb_wifi_enter = rb_wifi.clone();
    let st_enter = state;
    let on_enter = Rc::new(move || {
        if !rb_wired_enter.is_active() && !rb_wifi_enter.is_active() {
            rb_wired_enter.set_active(true);
        } else if !st_enter.borrow().net_ok {
            run_check();
        }
    });

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "network_title"));
        type_lbl.set_text(tr(lang, "net_type"));
        rb_wired.set_label(Some(tr(lang, "net_wired")));
        if iwctl_avail {
            rb_wifi.set_label(Some(tr(lang, "net_wifi")));
        } else {
            rb_wifi.set_label(Some(&format!(
                "{} — {}",
                tr(lang, "net_wifi"),
                tr(lang, "net_host_only")
            )));
        }
        check_btn.set_label(tr(lang, "net_check"));
        l_iface.set_text(tr(lang, "net_iface"));
        l_ssid.set_text(tr(lang, "net_ssid"));
        l_pass.set_text(tr(lang, "net_pass"));
        scan_btn.set_label(tr(lang, "net_scan"));
        connect_btn.set_label(tr(lang, "net_connect"));
    });

    Page {
        root,
        retranslate,
        on_enter,
        validate: Rc::new(|s| {
            if !s.net_ok {
                Some(tr(s.lang, "err_no_net").into())
            } else {
                None
            }
        }),
    }
}

// ─────────────────────────── 3. RegionPage (Timezone + Keyboard) ───────────────────────────

pub fn build_region(state: SharedState, kb_mode: &Rc<Cell<bool>>) -> Page {
    let (root, title, body) = page_shell();
    let tz_map = Rc::new(sys::load_timezones());

    let form_grid = Grid::new();
    form_grid.set_column_spacing(16);
    form_grid.set_row_spacing(10);

    let l_region = form_label();
    let l_city = form_label();
    let region_combo = Combo::new(280, kb_mode);
    let city_combo = Combo::new(280, kb_mode);
    region_combo.button.set_halign(Align::Start);
    city_combo.button.set_halign(Align::Start);

    let reg_items: Vec<(String, String)> = tz_map
        .keys()
        .map(|r| (r.clone(), r.clone()))
        .collect();
    region_combo.set_items(reg_items);
    // Ничего не выбрано заранее: пользователь выбирает регион и город осознанно
    region_combo.set_selected_index(None, false);
    city_combo.set_selected_index(None, false);
    city_combo.set_sensitive(false);

    {
        let tz_map = tz_map.clone();
        let city_combo = city_combo.clone();
        let state = state.clone();
        region_combo.connect_changed(move |_, reg_opt| {
            state.borrow_mut().timezone = None;
            if let Some(reg) = reg_opt {
                let cities = tz_map.get(&reg).cloned().unwrap_or_default();
                let items: Vec<(String, String)> =
                    cities.into_iter().map(|c| (c.clone(), c)).collect();
                city_combo.set_items(items);
                city_combo.set_selected_index(None, false);
                city_combo.set_sensitive(true);
            } else {
                city_combo.set_items(Vec::new());
                city_combo.set_selected_index(None, false);
                city_combo.set_sensitive(false);
            }
        });
    }
    {
        let region_combo = region_combo.clone();
        let state = state.clone();
        city_combo.connect_changed(move |_, city_opt| {
            if let (Some(reg), Some(city)) = (region_combo.selected_data(), city_opt) {
                state.borrow_mut().timezone = Some(format!("{reg}/{city}"));
            } else {
                state.borrow_mut().timezone = None;
            }
        });
    }

    let l_kb1 = form_label();
    let l_kb2 = form_label();
    let l_toggle = form_label();
    let kb1_combo = Combo::new(280, kb_mode);
    let kb2_combo = Combo::new(280, kb_mode);
    let toggle_combo = Combo::new(220, kb_mode);
    kb1_combo.button.set_halign(Align::Start);
    kb2_combo.button.set_halign(Align::Start);
    toggle_combo.button.set_halign(Align::Start);
    l_kb1.set_margin_top(10);
    kb1_combo.button.set_margin_top(10);

    kb1_combo.set_items(
        PRIMARY_KB_LAYOUTS
            .iter()
            .map(|(c, ru, _)| ((*c).into(), (*ru).into()))
            .collect(),
    );
    let mut kb2_init = vec![(String::new(), "Нет".into())];
    kb2_init.extend(
        PRIMARY_KB_LAYOUTS
            .iter()
            .map(|(c, ru, _)| ((*c).into(), (*ru).into())),
    );
    kb2_combo.set_items(kb2_init);
    toggle_combo.set_items(
        KB_TOGGLES
            .iter()
            .map(|(k, ru, _, _, _)| ((*k).into(), (*ru).into()))
            .collect(),
    );

    kb1_combo.set_selected_data(&state.borrow().kb_layout1, false);
    kb2_combo.set_selected_data(&state.borrow().kb_layout2, false);
    toggle_combo.set_selected_data(&state.borrow().kb_toggle, false);

    let kb_note = Label::new(None);
    kb_note.add_css_class("muted");
    kb_note.set_halign(Align::Start);
    kb_note.set_xalign(0.0);
    kb_note.set_wrap(true);

    form_grid.attach(&l_region, 0, 0, 1, 1);
    form_grid.attach(&region_combo.button, 1, 0, 1, 1);
    form_grid.attach(&l_city, 0, 1, 1, 1);
    form_grid.attach(&city_combo.button, 1, 1, 1, 1);
    form_grid.attach(&l_kb1, 0, 2, 1, 1);
    form_grid.attach(&kb1_combo.button, 1, 2, 1, 1);
    form_grid.attach(&l_kb2, 0, 3, 1, 1);
    form_grid.attach(&kb2_combo.button, 1, 3, 1, 1);
    form_grid.attach(&l_toggle, 0, 4, 1, 1);
    form_grid.attach(&toggle_combo.button, 1, 4, 1, 1);
    form_grid.attach(&kb_note, 1, 5, 1, 1);

    let update_kb_note: Rc<dyn Fn()> = {
        let state = state.clone();
        let toggle_combo = toggle_combo.clone();
        let kb_note = kb_note.clone();
        Rc::new(move || {
            let mut s = state.borrow_mut();
            let lang = s.lang;
            let (console_km, layouts, opts) = config_gen::resolve_keyboard(&s);
            let multi = layouts.len() >= 2;
            toggle_combo.set_sensitive(multi);
            let font = config_gen::pick_console_font(lang);
            let (desc, note) = if multi {
                let tlabel = KB_TOGGLES
                    .iter()
                    .find(|(k, _, _, _, _)| *k == opts)
                    .map(|(_, ru, en, _, _)| if lang == Lang::Ru { *ru } else { *en })
                    .unwrap_or("Alt + Shift");
                let joined = layouts.join(", ");
                (format!("{joined} ({tlabel})"), format!("{joined} — {tlabel}"))
            } else {
                (layouts[0].clone(), tr(lang, "kb_note_single").into())
            };
            kb_note.set_text(&format!("{note}\n{}: {console_km} / {font}", tr(lang, "kb_console")));
            s.kb_desc = desc;
        })
    };

    {
        let st = state.clone();
        let upd = update_kb_note.clone();
        kb1_combo.connect_changed(move |_, val| {
            st.borrow_mut().kb_layout1 = val.unwrap_or_else(|| "us".into());
            upd();
        });
    }
    {
        let st = state.clone();
        let upd = update_kb_note.clone();
        kb2_combo.connect_changed(move |_, val| {
            st.borrow_mut().kb_layout2 = val.unwrap_or_default();
            upd();
        });
    }
    {
        let st = state;
        let upd = update_kb_note.clone();
        toggle_combo.connect_changed(move |_, val| {
            if let Some(v) = val {
                st.borrow_mut().kb_toggle = v;
            }
            upd();
        });
    }

    body.append(&form_grid);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "region_title"));
        l_region.set_text(tr(lang, "tz_region"));
        l_city.set_text(tr(lang, "tz_city"));
        region_combo.set_placeholder(tr(lang, "tz_pick_region"));
        city_combo.set_placeholder(tr(lang, "tz_pick_city"));
        l_kb1.set_text(tr(lang, "kb_layout1"));
        l_kb2.set_text(tr(lang, "kb_layout2"));
        l_toggle.set_text(tr(lang, "kb_toggle"));

        let kb1_labels: Vec<String> = PRIMARY_KB_LAYOUTS
            .iter()
            .map(|(_, ru, en)| (if lang == Lang::Ru { *ru } else { *en }).into())
            .collect();
        kb1_combo.set_item_labels(&kb1_labels);

        let mut kb2_labels = vec![tr(lang, "kb_none").to_string()];
        kb2_labels.extend(kb1_labels);
        kb2_combo.set_item_labels(&kb2_labels);

        let tog_labels: Vec<String> = KB_TOGGLES
            .iter()
            .map(|(_, ru, en, _, _)| (if lang == Lang::Ru { *ru } else { *en }).into())
            .collect();
        toggle_combo.set_item_labels(&tog_labels);

        update_kb_note();
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(|s| {
            if s.timezone.as_deref().unwrap_or("").is_empty() {
                Some(tr(s.lang, "err_no_tz").into())
            } else {
                None
            }
        }),
    }
}

// ─────────────────────────── 4. DiskPage ───────────────────────────

pub fn build_disk(state: SharedState, kb_mode: &Rc<Cell<bool>>) -> Page {
    let (root, title, body) = page_shell();

    let warn = Label::new(None);
    warn.add_css_class("warning-text");
    warn.set_halign(Align::Start);

    let refresh_btn = Button::new();
    attach_kb_focus(&refresh_btn, kb_mode);

    let top = GtkBox::new(Orientation::Horizontal, 12);
    top.append(&warn);
    let sp = GtkBox::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    top.append(&sp);
    top.append(&refresh_btn);

    let empty = Label::new(None);
    empty.add_css_class("muted");
    empty.set_halign(Align::Start);

    let list_box = GtkBox::new(Orientation::Vertical, 4);
    let scroll = ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list_box));

    let refresh: Rc<dyn Fn()> = {
        let state = state.clone();
        let list_box = list_box.clone();
        let empty = empty.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(sys::list_disks());
            });
            let st_c = state.clone();
            let lb_c = list_box.clone();
            let em_c = empty.clone();
            glib::timeout_add_local(Duration::from_millis(40), move || match rx.try_recv() {
                Ok(disks) => {
                    em_c.set_visible(disks.is_empty());
                    let mut sel = st_c.borrow().disk.clone();
                    // Скрытый лидер группы: даже один диск рисуется круглой радиокнопкой
                    // и не снимается повторным кликом.
                    let head = CheckButton::new();
                    head.set_visible(false);
                    lb_c.append(&head);
                    if let Some(ref sp) = sel {
                        if !disks.iter().any(|d| d.path == *sp) {
                            sel = None;
                        }
                    }
                    for d in disks {
                        let desc = d.display_line();
                        let rb = CheckButton::with_label(&desc);
                        rb.set_group(Some(&head));
                        if sel.as_deref() == Some(d.path.as_str()) {
                            rb.set_active(true);
                        }
                        let st_s = st_c.clone();
                        let p = d.path.clone();
                        let sz = d.size_bytes;
                        rb.connect_toggled(move |b| {
                            if b.is_active() {
                                let mut s = st_s.borrow_mut();
                                s.disk = Some(p.clone());
                                s.disk_desc = Some(desc.clone());
                                s.disk_size = sz;
                            }
                        });
                        lb_c.append(&rb);
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        })
    };

    {
        let rf = refresh.clone();
        refresh_btn.connect_clicked(move |_| rf());
    }

    body.append(&top);
    body.append(&empty);
    body.append(&scroll);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "disk_title"));
        warn.set_text(&format!("⚠ {}", tr(lang, "disk_warn")));
        refresh_btn.set_label(tr(lang, "refresh"));
        empty.set_text(tr(lang, "no_disks"));
    });

    Page {
        root,
        retranslate,
        on_enter: refresh,
        validate: Rc::new(|s| {
            if s.disk.is_none() {
                Some(tr(s.lang, "err_no_disk").into())
            } else {
                None
            }
        }),
    }
}

// ─────────────────────────── 5. PartitioningPage ───────────────────────────

pub fn build_partitioning(
    state: SharedState,
    kb_mode: &Rc<Cell<bool>>,
    overlay: OverlayHost,
) -> Page {
    let (root, title, body) = page_shell();

    let rb_wipe = CheckButton::with_label("");
    let rb_manual = CheckButton::with_label("");
    rb_manual.set_group(Some(&rb_wipe));
    rb_wipe.set_active(true);

    let fw_label = Label::new(Some(if sys::is_uefi() {
        "UEFI"
    } else {
        "BIOS (Legacy)"
    }));
    fw_label.add_css_class("muted");

    let mode_row = GtkBox::new(Orientation::Horizontal, 20);
    mode_row.append(&rb_wipe);
    mode_row.append(&rb_manual);
    let sp = GtkBox::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    mode_row.append(&sp);
    mode_row.append(&fw_label);

    // --- Блок «Стереть диск» ---
    let wipe_group = TitledGroupBox::new();
    let w_grid = Grid::new();
    w_grid.set_column_spacing(16);
    w_grid.set_row_spacing(6);

    let l_fs = form_label();
    let fs_combo = Combo::new(160, kb_mode);
    fs_combo.button.set_halign(Align::Start);
    fs_combo.set_items(FILESYSTEMS.iter().map(|f| ((*f).into(), (*f).into())).collect());
    fs_combo.set_selected_data("ext4", false);

    let cb_subvols = CheckButton::new();
    cb_subvols.set_active(true);
    let cb_compress = CheckButton::new();
    cb_compress.set_active(true);
    let cb_home = CheckButton::new();

    let l_root = form_label();
    let adj = Adjustment::new(40.0, 15.0, 4096.0, 1.0, 10.0, 0.0);
    let root_spin = SpinButton::new(Some(&adj), 1.0, 0);
    root_spin.set_size_request(140, -1);
    let root_unit = Label::new(Some("GiB"));
    root_unit.add_css_class("muted");
    let root_row = GtkBox::new(Orientation::Horizontal, 6);
    root_row.append(&root_spin);
    root_row.append(&root_unit);

    let cb_luks = CheckButton::new();
    let l_lp1 = form_label();
    let luks_pass = PasswordEntry::new();
    luks_pass.set_size_request(240, -1);
    luks_pass.set_halign(Align::Start);
    let l_lp2 = form_label();
    let luks_pass2 = PasswordEntry::new();
    luks_pass2.set_size_request(240, -1);
    luks_pass2.set_halign(Align::Start);
    let luks_note = Label::new(None);
    luks_note.add_css_class("muted");
    luks_note.set_halign(Align::Start);
    luks_note.set_xalign(0.0);
    luks_note.set_wrap(true);

    w_grid.attach(&l_fs, 0, 0, 1, 1);
    w_grid.attach(&fs_combo.button, 1, 0, 1, 1);
    w_grid.attach(&cb_subvols, 1, 1, 1, 1);
    w_grid.attach(&cb_compress, 1, 2, 1, 1);
    w_grid.attach(&cb_home, 1, 3, 1, 1);
    w_grid.attach(&l_root, 0, 4, 1, 1);
    w_grid.attach(&root_row, 1, 4, 1, 1);
    w_grid.attach(&cb_luks, 1, 5, 1, 1);
    w_grid.attach(&l_lp1, 0, 6, 1, 1);
    w_grid.attach(&luks_pass, 1, 6, 1, 1);
    w_grid.attach(&l_lp2, 0, 7, 1, 1);
    w_grid.attach(&luks_pass2, 1, 7, 1, 1);
    w_grid.attach(&luks_note, 1, 8, 1, 1);

    let wipe_scroll = ScrolledWindow::new();
    wipe_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    wipe_scroll.set_propagate_natural_height(true);
    wipe_scroll.set_max_content_height(310);
    wipe_scroll.set_child(Some(&w_grid));
    wipe_group.body.append(&wipe_scroll);

    // --- Блок «Вручную» ---
    let manual_group = TitledGroupBox::new();
    manual_group.widget.set_vexpand(true);
    manual_group.widget.set_visible(false);

    let manual_hint = Label::new(None);
    manual_hint.add_css_class("muted");
    manual_hint.set_halign(Align::Start);
    manual_hint.set_xalign(0.0);
    manual_hint.set_wrap(true);
    manual_hint.set_width_chars(1);
    manual_hint.set_max_width_chars(62);
    manual_hint.set_hexpand(true);

    let edit_btn = Button::new();
    let refresh_btn = Button::new();
    attach_kb_focus(&edit_btn, kb_mode);
    attach_kb_focus(&refresh_btn, kb_mode);

    let m_top = GtkBox::new(Orientation::Horizontal, 8);
    m_top.set_valign(Align::Start);
    m_top.append(&manual_hint);
    m_top.append(&edit_btn);
    m_top.append(&refresh_btn);

    let no_parts = Label::new(None);
    no_parts.add_css_class("muted");
    no_parts.set_halign(Align::Start);

    let rows_box = GtkBox::new(Orientation::Vertical, 4);
    let m_scroll = ScrolledWindow::new();
    m_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    m_scroll.set_vexpand(true);
    m_scroll.set_child(Some(&rows_box));

    manual_group.body.append(&m_top);
    manual_group.body.append(&no_parts);
    manual_group.body.append(&m_scroll);

    // --- Нижняя сводка + предупреждения ---
    let summary_box = GtkBox::new(Orientation::Vertical, 2);
    let probe_ok_cell = Rc::new(Cell::new(false));

    let update_summary: Rc<dyn Fn()> = {
        let state = state.clone();
        let summary_box = summary_box.clone();
        let probe_ok_cell = probe_ok_cell.clone();
        Rc::new(move || {
            while let Some(c) = summary_box.first_child() {
                summary_box.remove(&c);
            }
            let mut s = state.borrow_mut();
            let lang = s.lang;
            let disk_shown = s
                .disk_desc
                .clone()
                .or_else(|| s.disk.clone())
                .unwrap_or_else(|| tr(lang, "not_set").into());

            if s.part_mode == PartMode::Manual {
                let mut rows = Vec::new();
                for p in &s.manual_parts {
                    let Some(ref mp) = p.mountpoint else { continue };
                    let act = tr(
                        lang,
                        if p.format {
                            "part_will_format"
                        } else {
                            "part_will_keep"
                        },
                    );
                    let fs = if p.format {
                        p.fs.as_str()
                    } else if !p.cur_fs.is_empty() {
                        p.cur_fs.as_str()
                    } else {
                        "—"
                    };
                    rows.push(format!("{} → {} ({act}, {fs})", p.path, mp));
                }
                if rows.is_empty() {
                    let l = Label::new(Some(&format!("⚠ {}", tr(lang, "err_no_root"))));
                    l.add_css_class("warning-text");
                    l.set_halign(Align::Start);
                    summary_box.append(&l);
                } else {
                    let h = Label::new(Some(tr(lang, "part_summary")));
                    h.add_css_class("teal-text");
                    h.set_halign(Align::Start);
                    let b = Label::new(Some(&rows.join("\n")));
                    b.add_css_class("muted");
                    b.set_halign(Align::Start);
                    b.set_xalign(0.0);
                    summary_box.append(&h);
                    summary_box.append(&b);
                }

                // Предупреждения уровня 2 (ТЗ 5.4)
                let mut warns = Vec::new();
                if !probe_ok_cell.get() && !s.manual_parts.is_empty() {
                    warns.push(tr(lang, "warn_no_probe").to_string());
                }
                for p in &s.manual_parts {
                    let Some(ref mp) = p.mountpoint else { continue };
                    if mp == "/" && p.size < 20 * 1024_u64.pow(3) {
                        warns.push(match lang {
                            Lang::Ru => format!(
                                "Под корень «/» отведено всего {}. Рекомендуется от 20 ГиБ.",
                                diskmap::human(p.size)
                            ),
                            Lang::En => format!(
                                "Only {} is allocated to root “/”. 20 GiB or more is advised.",
                                diskmap::human(p.size)
                            ),
                        });
                    }
                    if mp == "/boot" && p.size < 512 * 1024 * 1024 {
                        warns.push(match lang {
                            Lang::Ru => format!(
                                "«/boot» всего {}. С двумя ядрами место кончится — рекомендуется от 512 МиБ.",
                                diskmap::human(p.size)
                            ),
                            Lang::En => format!(
                                "“/boot” is only {}. 512 MiB or more is advised.",
                                diskmap::human(p.size)
                            ),
                        });
                    }
                    if mp == "/efi" && !p.format {
                        if let Some(free) = diskmap::esp_free(&p.path) {
                            if free < diskmap::ESP_MIN_FREE {
                                warns.push(match lang {
                                    Lang::Ru => format!(
                                        "На EFI-разделе {} свободно всего {}, загрузчику нужно около {}.",
                                        p.path,
                                        diskmap::human(free),
                                        diskmap::human(diskmap::ESP_MIN_FREE)
                                    ),
                                    Lang::En => format!(
                                        "EFI partition {} has only {} free, bootloader needs about {}.",
                                        p.path,
                                        diskmap::human(free),
                                        diskmap::human(diskmap::ESP_MIN_FREE)
                                    ),
                                });
                            }
                        }
                    }
                }
                for w in warns {
                    let wl = Label::new(Some(&format!("⚠ {w}")));
                    wl.add_css_class("amber-text");
                    wl.set_halign(Align::Start);
                    wl.set_wrap(true);
                    wl.set_xalign(0.0);
                    summary_box.append(&wl);
                }

                let n = s
                    .manual_parts
                    .iter()
                    .filter(|p| p.mountpoint.is_some())
                    .count();
                s.part_desc = format!(
                    "{} — {n} {}",
                    tr(lang, "part_mode_manual"),
                    tr(lang, "part_count")
                );
            } else {
                let mut bits = vec!["/boot 1 GiB fat32".to_string(), format!("/ {}", s.fs)];
                if config_gen::use_subvols(&s) {
                    bits.push("@, @home, @log, @pkg".into());
                }
                if config_gen::use_separate_home(&s) {
                    bits[1] = format!("/ {} {} GiB", s.fs, s.root_size_gib);
                    bits.push(format!("/home {}", s.fs));
                }
                if s.luks {
                    bits.push("LUKS".into());
                }
                bits.push(if sys::is_uefi() { "UEFI/GPT" } else { "BIOS/MBR" }.into());

                let w = Label::new(Some(&format!(
                    "⚠ {} {disk_shown}",
                    tr(lang, "part_wipe_warn")
                )));
                w.add_css_class("warning-text");
                w.set_halign(Align::Start);
                w.set_wrap(true);
                w.set_xalign(0.0);

                let b = Label::new(Some(&bits.join(" · ")));
                b.add_css_class("muted");
                b.set_halign(Align::Start);

                summary_box.append(&w);
                summary_box.append(&b);

                let mut d_parts = vec![tr(lang, "part_mode_wipe").to_string(), s.fs.clone()];
                if config_gen::use_subvols(&s) {
                    d_parts.push(tr(lang, "part_subvols_short").into());
                }
                if config_gen::use_separate_home(&s) {
                    d_parts.push(format!("/home, / {} GiB", s.root_size_gib));
                }
                if s.luks {
                    d_parts.push("LUKS".into());
                }
                s.part_desc = d_parts.join(" · ");
            }
        })
    };

    let syncing_wipe = Rc::new(Cell::new(false));
    let sync_wipe: Rc<dyn Fn()> = {
        let state = state.clone();
        let syncing_wipe = syncing_wipe.clone();
        let cb_subvols = cb_subvols.clone();
        let cb_compress = cb_compress.clone();
        let cb_home = cb_home.clone();
        let l_root = l_root.clone();
        let root_row = root_row.clone();
        let root_spin = root_spin.clone();
        let l_lp1 = l_lp1.clone();
        let luks_pass = luks_pass.clone();
        let l_lp2 = l_lp2.clone();
        let luks_pass2 = luks_pass2.clone();
        let luks_note = luks_note.clone();
        let update_summary = update_summary.clone();
        Rc::new(move || {
            if syncing_wipe.get() {
                return;
            }
            syncing_wipe.set(true);
            let max_gib = {
                let s = state.borrow();
                let btrfs = s.fs == "btrfs";
                cb_subvols.set_visible(btrfs);
                cb_compress.set_visible(btrfs);
                cb_home.set_visible(!config_gen::use_subvols(&s));
                let sep = config_gen::use_separate_home(&s);
                l_root.set_visible(sep);
                root_row.set_visible(sep);
                for w in [
                    l_lp1.upcast_ref::<gtk4::Widget>(),
                    luks_pass.upcast_ref(),
                    l_lp2.upcast_ref(),
                    luks_pass2.upcast_ref(),
                    luks_note.upcast_ref(),
                ] {
                    w.set_visible(s.luks);
                }
                config_gen::max_root_gib(&s).max(15) as f64
            };
            // После освобождения borrow() — безопасно менять диапазон SpinButton
            if s_has_disk(&state) {
                root_spin.set_range(15.0, max_gib);
            }
            syncing_wipe.set(false);
            update_summary();
        })
    };

    let reload_parts: Rc<dyn Fn()> = {
        let state = state.clone();
        let rows_box = rows_box.clone();
        let no_parts = no_parts.clone();
        let probe_ok_cell = probe_ok_cell.clone();
        let update_summary = update_summary.clone();
        let kb_mode = kb_mode.clone();
        Rc::new(move || {
            while let Some(c) = rows_box.first_child() {
                rows_box.remove(&c);
            }
            let (disk_opt, lang) = {
                let s = state.borrow();
                (s.disk.clone(), s.lang)
            };
            let mut parts = disk_opt
                .as_deref()
                .map(sys::list_partitions)
                .unwrap_or_default();

            // Bug 24: перенести назначения пользователя, если диск тот же
            {
                let mut s = state.borrow_mut();
                if s.manual_parts_disk == disk_opt {
                    let saved: HashMap<String, ManualPart> = s
                        .manual_parts
                        .iter()
                        .map(|p| (p.path.clone(), p.clone()))
                        .collect();
                    for p in &mut parts {
                        if let Some(old) = saved.get(&p.path) {
                            p.mountpoint = old.mountpoint.clone();
                            p.format = old.format;
                            p.fs = old.fs.clone();
                        }
                    }
                }
                s.manual_parts_disk = disk_opt.clone();
                s.manual_parts = parts.clone();
            }

            no_parts.set_visible(parts.is_empty());
            let (protect_map, probe_ok) = disk_opt
                .as_deref()
                .map(|d| diskmap::protection_map(d, false))
                .unwrap_or_default();
            probe_ok_cell.set(probe_ok);

            let uefi = sys::is_uefi();
            for (idx, part) in parts.into_iter().enumerate() {
                let protect = protect_map.get(&part.path).cloned().unwrap_or_default();
                let row = build_manual_row(
                    idx,
                    &part,
                    &protect,
                    uefi,
                    lang,
                    &kb_mode,
                    state.clone(),
                    update_summary.clone(),
                );
                rows_box.append(&row);
            }
            update_summary();
        })
    };

    // Связи контролов режима «Стереть диск»
    {
        let st = state.clone();
        let wg = wipe_group.widget.clone();
        let mg = manual_group.widget.clone();
        let us = update_summary.clone();
        rb_wipe.connect_toggled(move |b| {
            let wipe = b.is_active();
            st.borrow_mut().part_mode = if wipe { PartMode::Wipe } else { PartMode::Manual };
            wg.set_visible(wipe);
            mg.set_visible(!wipe);
            us();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        fs_combo.connect_changed(move |_, val| {
            if let Some(v) = val {
                st.borrow_mut().fs = v;
            }
            sw();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        cb_subvols.connect_toggled(move |b| {
            st.borrow_mut().btrfs_subvols = b.is_active();
            sw();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        cb_compress.connect_toggled(move |b| {
            st.borrow_mut().btrfs_compress = b.is_active();
            sw();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        cb_home.connect_toggled(move |b| {
            st.borrow_mut().separate_home = b.is_active();
            sw();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        root_spin.connect_value_changed(move |sp| {
            st.borrow_mut().root_size_gib = sp.value() as u32;
            sw();
        });
    }
    {
        let st = state.clone();
        let sw = sync_wipe.clone();
        cb_luks.connect_toggled(move |b| {
            st.borrow_mut().luks = b.is_active();
            sw();
        });
    }
    {
        let st = state.clone();
        luks_pass.connect_changed(move |e| st.borrow_mut().luks_password = e.text().into());
    }
    {
        let st = state.clone();
        luks_pass2.connect_changed(move |e| st.borrow_mut().luks_password2 = e.text().into());
    }
    {
        let rp = reload_parts.clone();
        refresh_btn.connect_clicked(move |_| {
            diskmap::release_stale_mnt();
            rp();
        });
    }
    {
        let st = state.clone();
        let ov = overlay;
        let rp = reload_parts.clone();
        edit_btn.connect_clicked(move |_| {
            let (disk_opt, lang) = {
                let s = st.borrow();
                (s.disk.clone(), s.lang)
            };
            let Some(disk) = disk_opt else {
                ov.say(tr(lang, "part_title"), tr(lang, "err_no_disk"), tr(lang, "ok"));
                return;
            };
            partedit::open_partition_editor(disk, lang, ov.clone(), rp.clone());
        });
    }

    body.append(&mode_row);
    body.append(&wipe_group.widget);
    body.append(&manual_group.widget);
    body.append(&summary_box);

    let on_enter = {
        let st = state.clone();
        let rp = reload_parts.clone();
        let sw = sync_wipe.clone();
        Rc::new(move || {
            diskmap::release_stale_mnt();
            let disk_opt = st.borrow().disk.clone();
            if let Some(ref d) = disk_opt {
                st.borrow_mut().sector_size = sys::detect_sector_size(d);
            }
            rp();
            sw();
        })
    };

    let rp_ret = reload_parts;
    let sw_ret = sync_wipe;
    let st_ret = state;
    let retranslate = Rc::new(move |lang: Lang| {
        let _ = &fs_combo; // удерживаем Rc<Combo> живым, иначе выпадашка ФС не открывается
        title.set_text(tr(lang, "part_title"));
        rb_wipe.set_label(Some(tr(lang, "part_mode_wipe")));
        rb_manual.set_label(Some(tr(lang, "part_mode_manual")));
        wipe_group.set_title(tr(lang, "part_mode_wipe"));
        manual_group.set_title(tr(lang, "part_mode_manual"));
        l_fs.set_text(tr(lang, "part_fs"));
        cb_subvols.set_label(Some(tr(lang, "part_subvols")));
        cb_compress.set_label(Some(tr(lang, "part_compress")));
        cb_home.set_label(Some(tr(lang, "part_sep_home")));
        l_root.set_text(tr(lang, "part_root_size"));
        cb_luks.set_label(Some(tr(lang, "part_luks")));
        l_lp1.set_text(tr(lang, "part_luks_pass"));
        l_lp2.set_text(tr(lang, "part_luks_pass2"));
        luks_note.set_text(tr(lang, "part_luks_note"));
        manual_hint.set_text(tr(lang, "part_manual_hint"));
        refresh_btn.set_label(tr(lang, "refresh"));
        edit_btn.set_label(tr(lang, "part_edit_btn"));
        no_parts.set_text(tr(lang, "part_no_parts"));
        if st_ret.borrow().disk.is_some() {
            rp_ret();
        }
        sw_ret();
    });

    Page {
        root,
        retranslate,
        on_enter,
        validate: Rc::new(validate_part),
    }
}

fn s_has_disk(state: &SharedState) -> bool {
    state.borrow().disk_size > 0
}

fn build_manual_row(
    idx: usize,
    part: &ManualPart,
    protect: &str,
    uefi: bool,
    lang: Lang,
    kb_mode: &Rc<Cell<bool>>,
    state: SharedState,
    on_change: Rc<dyn Fn()>,
) -> GtkBox {
    let cur_fs_disp = if !part.raw_fs.is_empty() {
        part.raw_fs.as_str()
    } else if !part.cur_fs.is_empty() {
        part.cur_fs.as_str()
    } else {
        "—"
    };
    let info = Label::new(Some(&format!(
        "{}   {}   {}",
        part.path,
        diskmap::human(part.size),
        cur_fs_disp
    )));
    info.set_xalign(0.0);
    info.set_size_request(250, -1);
    info.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    let mount_cb = Combo::new(130, kb_mode);
    let mut mp_items = vec![(String::new(), tr(lang, "part_mount_none").to_string())];
    for &mp in MOUNTPOINTS {
        if mp == "/efi" && !uefi {
            continue;
        }
        mp_items.push((mp.into(), mp.into()));
    }
    mount_cb.set_items(mp_items);
    mount_cb.set_selected_data(part.mountpoint.as_deref().unwrap_or(""), false);

    let fmt_cb = CheckButton::with_label(tr(lang, "part_col_format"));
    fmt_cb.set_active(part.format);

    let fs_cb = Combo::new(96, kb_mode);
    fs_cb.set_items(
        MANUAL_FILESYSTEMS
            .iter()
            .map(|f| ((*f).into(), (*f).into()))
            .collect(),
    );
    fs_cb.set_selected_data(&part.fs, false);

    let row = GtkBox::new(Orientation::Horizontal, 10);
    row.append(&info);
    row.append(&mount_cb.button);
    row.append(&fmt_cb);
    row.append(&fs_cb.button);

    let syncing = Rc::new(Cell::new(false));
    let protect_str = protect.to_string();
    let cur_fs = part.cur_fs.clone();

    let apply_rules: Rc<dyn Fn(bool)> = {
        let mount_cb = mount_cb.clone();
        let fmt_cb = fmt_cb.clone();
        let fs_cb = fs_cb.clone();
        let syncing = syncing.clone();
        Rc::new(move |notify: bool| {
            if syncing.get() {
                return;
            }
            syncing.set(true);

            let mp_raw = mount_cb.selected_data().unwrap_or_default();
            let mp_opt = if mp_raw.is_empty() {
                None
            } else {
                Some(mp_raw)
            };

            match mp_opt.as_deref() {
                Some("swap") => {
                    fmt_cb.set_active(true);
                    fmt_cb.set_sensitive(false);
                    fs_cb.set_sensitive(false);
                }
                Some("/efi") => {
                    fs_cb.set_selected_data("fat32", false);
                    fs_cb.set_sensitive(false);
                    fmt_cb.set_sensitive(true);
                    if !diskmap::is_fat(&cur_fs) {
                        fmt_cb.set_active(true);
                        fmt_cb.set_sensitive(false);
                    }
                }
                Some(_) => {
                    fmt_cb.set_sensitive(true);
                    if cur_fs.is_empty() {
                        fmt_cb.set_active(true);
                        fmt_cb.set_sensitive(false);
                    }
                    fs_cb.set_sensitive(fmt_cb.is_active());
                }
                None => {
                    fmt_cb.set_sensitive(false);
                    fs_cb.set_sensitive(false);
                }
            }

            if !protect_str.is_empty() {
                fmt_cb.set_active(false);
                fmt_cb.set_sensitive(false);
                fs_cb.set_sensitive(false);
                fmt_cb.set_tooltip_text(Some(&protect_str));
            } else {
                fmt_cb.set_tooltip_text(None);
            }

            {
                let mut s = state.borrow_mut();
                if let Some(slot) = s.manual_parts.get_mut(idx) {
                    slot.mountpoint = mp_opt;
                    slot.format = fmt_cb.is_active();
                    slot.fs = fs_cb.selected_data().unwrap_or_else(|| "ext4".into());
                }
            }
            syncing.set(false);
            if notify {
                on_change();
            }
        })
    };

    apply_rules(false);

    {
        let ar = apply_rules.clone();
        mount_cb.connect_changed(move |_, _| ar(true));
    }
    {
        let ar = apply_rules.clone();
        fmt_cb.connect_toggled(move |_| ar(true));
    }
    {
        let ar = apply_rules;
        fs_cb.connect_changed(move |_, _| ar(true));
    }

    row
}

pub fn validate_part(s: &InstallState) -> Option<String> {
    let lang = s.lang;
    if s.part_mode == PartMode::Manual {
        let mps: Vec<&str> = s
            .manual_parts
            .iter()
            .filter_map(|p| p.mountpoint.as_deref())
            .collect();
        if !mps.contains(&"/") {
            return Some(tr(lang, "err_no_root").into());
        }
        if !mps.contains(&"/boot") {
            return Some(tr(lang, "err_no_boot").into());
        }
        let mut uniq = std::collections::HashSet::new();
        for &m in &mps {
            if !uniq.insert(m) {
                return Some(tr(lang, "err_dup_mount").into());
            }
        }
        for p in &s.manual_parts {
            let Some(ref mp) = p.mountpoint else { continue };
            let eff_fs = if p.format {
                p.fs.to_ascii_lowercase()
            } else {
                let c = p.cur_fs.to_ascii_lowercase();
                if c.is_empty() {
                    return Some(match lang {
                        Lang::Ru => format!(
                            "На разделе {} нет файловой системы, а он назначен на «{mp}».\nЛибо поставьте галку «Форматировать», либо снимите точку монтирования.",
                            p.path
                        ),
                        Lang::En => format!(
                            "Partition {} has no filesystem but is assigned to “{mp}”.\nEither tick “Format” or clear the mountpoint.",
                            p.path
                        ),
                    });
                }
                c
            };
            if mp == "/" && !diskmap::is_linux_fs(&eff_fs) {
                return Some(match lang {
                    Lang::Ru => format!(
                        "Корень «/» стоит на файловой системе {eff_fs} — система туда не поставится.\nПоставьте галку «Форматировать» и выберите ext4 или btrfs."
                    ),
                    Lang::En => format!(
                        "Root “/” sits on a {eff_fs} filesystem — cannot install there.\nTick “Format” and choose ext4 or btrfs."
                    ),
                });
            }
            if mp == "/boot" && !diskmap::is_linux_fs(&eff_fs) && !diskmap::is_fat(&eff_fs) {
                return Some(match lang {
                    Lang::Ru => format!(
                        "«/boot» стоит на файловой системе {eff_fs} — загрузчик оттуда не запустится.\nПоставьте галку «Форматировать» и выберите ext4."
                    ),
                    Lang::En => format!(
                        "“/boot” sits on a {eff_fs} filesystem — the bootloader will not start.\nTick “Format” and choose ext4."
                    ),
                });
            }
            if mp == "/efi" && !diskmap::is_fat(&eff_fs) {
                return Some(match lang {
                    Lang::Ru => format!(
                        "«/efi» стоит на файловой системе {eff_fs}, а EFI-раздел обязан быть FAT32."
                    ),
                    Lang::En => format!(
                        "“/efi” sits on a {eff_fs} filesystem, but an EFI partition must be FAT32."
                    ),
                });
            }
        }
        return None;
    }

    // Режим «Стереть диск»
    let avail = config_gen::available_mib(s);
    if avail.saturating_sub(config_gen::ROOT_START_MIB) < 8 * 1024 {
        return Some(tr(lang, "err_disk_small").into());
    }
    if config_gen::use_separate_home(s) {
        let root_mib = s.root_size_gib as u64 * 1024;
        if avail
            .saturating_sub(config_gen::ROOT_START_MIB)
            .saturating_sub(root_mib)
            < 8 * 1024
        {
            return Some(tr(lang, "err_root_size").into());
        }
    }
    if s.luks {
        if s.luks_password.is_empty() {
            return Some(tr(lang, "err_luks_empty").into());
        }
        if s.luks_password != s.luks_password2 {
            return Some(tr(lang, "err_luks_pass").into());
        }
    }
    None
}
