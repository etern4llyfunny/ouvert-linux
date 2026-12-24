use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, Entry, Grid, Label, Orientation, PasswordEntry,
    PolicyType, ProgressBar, ScrolledWindow, TextView,
};

use crate::i18n::tr;
use crate::pages::{form_label, page_shell, Page};
use crate::install::Installation;
use crate::state::{
    InstallState, Lang, SharedState, BROWSERS, DESKTOP_ENVIRONMENTS, EDITORS, GFX_DRIVERS,
    KERNEL_CHOICES, NO_DESKTOP_PROFILE, WINDOW_MANAGERS,
};
use crate::sys;
use crate::widgets::{attach_kb_focus, Combo, OverlayHost, TitledGroupBox};

// ─────────────────────────── 6. UserPage ───────────────────────────

pub fn build_user(state: SharedState) -> Page {
    let (root, title, body) = page_shell();
    let grid = Grid::new();
    grid.set_column_spacing(16);
    grid.set_row_spacing(12);

    let l_user = form_label();
    let l_p1 = form_label();
    let l_p2 = form_label();
    let l_rp1 = form_label();
    let l_rp2 = form_label();
    let l_host = form_label();

    let e_user = Entry::new();
    let e_p1 = PasswordEntry::new();
    let e_p2 = PasswordEntry::new();
    let e_rp1 = PasswordEntry::new();
    let e_rp2 = PasswordEntry::new();
    let e_host = Entry::new();
    e_host.set_text("ouvert");

    for w in [
        e_user.upcast_ref::<gtk4::Widget>(),
        e_p1.upcast_ref(),
        e_p2.upcast_ref(),
        e_rp1.upcast_ref(),
        e_rp2.upcast_ref(),
        e_host.upcast_ref(),
    ] {
        w.set_size_request(320, -1);
        w.set_halign(Align::Start);
    }

    let root_note = Label::new(None);
    root_note.add_css_class("muted");
    root_note.set_halign(Align::Start);
    root_note.set_xalign(0.0);
    root_note.set_wrap(true);
    root_note.set_max_width_chars(48);

    {
        let st = state.clone();
        e_user.connect_changed(move |e| st.borrow_mut().username = e.text().trim().into());
    }
    {
        let st = state.clone();
        e_p1.connect_changed(move |e| st.borrow_mut().password = e.text().into());
    }
    {
        let st = state.clone();
        e_p2.connect_changed(move |e| st.borrow_mut().password2 = e.text().into());
    }
    {
        let st = state.clone();
        e_rp1.connect_changed(move |e| st.borrow_mut().root_password = e.text().into());
    }
    {
        let st = state.clone();
        e_rp2.connect_changed(move |e| st.borrow_mut().root_password2 = e.text().into());
    }
    {
        let st = state;
        e_host.connect_changed(move |e| st.borrow_mut().hostname = e.text().trim().into());
    }

    grid.attach(&l_user, 0, 0, 1, 1);
    grid.attach(&e_user, 1, 0, 1, 1);
    grid.attach(&l_p1, 0, 1, 1, 1);
    grid.attach(&e_p1, 1, 1, 1, 1);
    grid.attach(&l_p2, 0, 2, 1, 1);
    grid.attach(&e_p2, 1, 2, 1, 1);
    grid.attach(&l_rp1, 0, 3, 1, 1);
    grid.attach(&e_rp1, 1, 3, 1, 1);
    grid.attach(&l_rp2, 0, 4, 1, 1);
    grid.attach(&e_rp2, 1, 4, 1, 1);
    grid.attach(&root_note, 1, 5, 1, 1);
    grid.attach(&l_host, 0, 6, 1, 1);
    grid.attach(&e_host, 1, 6, 1, 1);

    body.append(&grid);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "user_title"));
        l_user.set_text(tr(lang, "username"));
        l_p1.set_text(tr(lang, "password"));
        l_p2.set_text(tr(lang, "password2"));
        l_rp1.set_text(tr(lang, "root_password"));
        l_rp2.set_text(tr(lang, "root_password2"));
        root_note.set_text(tr(lang, "root_password_note"));
        l_host.set_text(tr(lang, "hostname"));
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(validate_user),
    }
}

pub fn validate_user(s: &InstallState) -> Option<String> {
    let l = s.lang;
    if s.username.is_empty() || s.password.is_empty() {
        return Some(tr(l, "err_user").into());
    }
    if !sys::valid_username_fmt(&s.username) {
        return Some(tr(l, "err_user_fmt").into());
    }
    if sys::taken_user_names().contains(&s.username) {
        return Some(match l {
            Lang::Ru => format!(
                "Имя «{}» уже занято системой (служебный пользователь или группа).\nВыберите другое.",
                s.username
            ),
            Lang::En => format!(
                "The name “{}” is already used by the system (a service user or group).\nChoose another one.",
                s.username
            ),
        });
    }
    if s.password != s.password2 {
        return Some(tr(l, "err_pass").into());
    }
    if s.root_password != s.root_password2 {
        return Some(tr(l, "err_root_pass").into());
    }
    if !sys::valid_hostname_fmt(&s.hostname) {
        return Some(tr(l, "err_host").into());
    }
    None
}

// ─────────────────────────── 7. DesktopPage ───────────────────────────

pub fn build_desktop(state: SharedState, overlay: OverlayHost) -> Page {
    let (root, title, body) = page_shell();

    let de_box = TitledGroupBox::new();
    de_box.widget.set_hexpand(true);
    let wm_box = TitledGroupBox::new();
    wm_box.widget.set_hexpand(true);

    let syncing = Rc::new(Cell::new(false));
    let profile_cbs: Rc<Vec<(CheckButton, &'static str)>> = {
        let mut cbs = Vec::new();
        for (gbox, items) in [
            (&de_box.body, DESKTOP_ENVIRONMENTS),
            (&wm_box.body, WINDOW_MANAGERS),
        ] {
            for &(disp, prof, _) in items {
                let cb = CheckButton::with_label(disp);
                if state.borrow().profiles.iter().any(|p| p == prof) {
                    cb.set_active(true);
                }
                let st = state.clone();
                let sy = syncing.clone();
                cb.connect_toggled(move |b| {
                    if sy.get() {
                        return;
                    }
                    let mut s = st.borrow_mut();
                    if b.is_active() {
                        s.profiles.retain(|p| p != NO_DESKTOP_PROFILE);
                        if !s.profiles.iter().any(|p| p == prof) {
                            s.profiles.push(prof.into());
                        }
                    } else {
                        s.profiles.retain(|p| p != prof);
                    }
                });
                gbox.append(&cb);
                cbs.push((cb, prof));
            }
        }
        Rc::new(cbs)
    };

    let cb_none = CheckButton::new();
    cb_none.set_margin_top(6);
    {
        let initial_none = state.borrow().no_desktop();
        if initial_none {
            syncing.set(true);
            cb_none.set_active(true);
            for (cb, _) in profile_cbs.iter() {
                cb.set_active(false);
                cb.set_sensitive(false);
            }
            syncing.set(false);
        }
    }
    {
        let st = state.clone();
        let sy = syncing.clone();
        let cbs = profile_cbs.clone();
        let ov = overlay;
        cb_none.connect_toggled(move |b| {
            if sy.get() {
                return;
            }
            if b.is_active() {
                let lang = st.borrow().lang;
                let st_c = st.clone();
                let sy_c = sy.clone();
                let cbs_c = cbs.clone();
                let b_c = b.clone();
                ov.confirm(
                    tr(lang, "no_desktop_confirm_title"),
                    tr(lang, "no_desktop_confirm_text"),
                    tr(lang, "no_desktop_confirm_yes"),
                    tr(lang, "cancel"),
                    false,
                    move |ok| {
                        sy_c.set(true);
                        if ok {
                            for (cb, _) in cbs_c.iter() {
                                cb.set_active(false);
                                cb.set_sensitive(false);
                            }
                            st_c.borrow_mut().profiles = vec![NO_DESKTOP_PROFILE.into()];
                        } else {
                            b_c.set_active(false);
                        }
                        sy_c.set(false);
                    },
                );
            } else {
                sy.set(true);
                for (cb, _) in cbs.iter() {
                    cb.set_sensitive(true);
                }
                st.borrow_mut()
                    .profiles
                    .retain(|p| p != NO_DESKTOP_PROFILE);
                sy.set(false);
            }
        });
    }

    let row = GtkBox::new(Orientation::Horizontal, 16);
    row.set_margin_top(8);
    row.append(&de_box.widget);
    row.append(&wm_box.widget);

    let scroll = ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&row));
    body.append(&scroll);
    body.append(&cb_none);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "desktop_title"));
        de_box.set_title(tr(lang, "de_group"));
        wm_box.set_title(tr(lang, "wm_group"));
        cb_none.set_label(Some(tr(lang, "no_desktop")));
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(|s| {
            if s.profiles.is_empty() {
                Some(tr(s.lang, "err_no_desktop").into())
            } else {
                None
            }
        }),
    }
}

// ─────────────────────────── 8. GfxPage ───────────────────────────

pub fn build_gfx(state: SharedState) -> Page {
    let (root, title, body) = page_shell();
    let hint = Label::new(None);
    hint.add_css_class("muted");
    hint.set_halign(Align::Start);
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    body.append(&hint);

    let nv_warn = Label::new(None);
    nv_warn.add_css_class("amber-text");
    nv_warn.set_halign(Align::Start);
    nv_warn.set_xalign(0.0);
    nv_warn.set_wrap(true);
    nv_warn.set_visible(sys::has_nvidia_gpu());
    body.append(&nv_warn);

    let mut rbs: Vec<(CheckButton, &'static str)> = Vec::new();
    let mut head: Option<CheckButton> = None;
    for &drv in GFX_DRIVERS {
        let rb = CheckButton::new();
        if let Some(ref g) = head {
            rb.set_group(Some(g));
        } else {
            head = Some(rb.clone());
        }
        if drv == state.borrow().gfx {
            rb.set_active(true);
        }
        let st = state.clone();
        rb.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().gfx = drv.into();
            }
        });
        body.append(&rb);
        rbs.push((rb, drv));
    }

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "gfx_title"));
        hint.set_text(tr(lang, "gfx_hint"));
        nv_warn.set_text(tr(lang, "gfx_nvidia_detected"));
        for (rb, drv) in &rbs {
            rb.set_label(Some(tr(lang, drv)));
        }
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(|_| None),
    }
}

// ─────────────────────────── 9. SoftwarePage ───────────────────────────

pub fn build_software(state: SharedState) -> Page {
    let (root, title, body) = page_shell();

    let inner = GtkBox::new(Orientation::Vertical, 6);
    inner.set_margin_end(6);

    let lbl_b = form_label();
    lbl_b.add_css_class("section-title");
    inner.append(&lbl_b);

    let mut none_rbs: Vec<CheckButton> = Vec::new();
    let mut head_b: Option<CheckButton> = None;
    let cur_b = state.borrow().browser.clone();
    for &(pkg, name) in BROWSERS {
        let rb = CheckButton::with_label(name);
        if let Some(ref g) = head_b {
            rb.set_group(Some(g));
        } else {
            head_b = Some(rb.clone());
        }
        if pkg == cur_b {
            rb.set_active(true);
        }
        let st = state.clone();
        rb.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().browser = pkg.into();
            }
        });
        if pkg.is_empty() {
            none_rbs.push(rb.clone());
        }
        inner.append(&rb);
    }

    let editor_box = GtkBox::new(Orientation::Vertical, 6);
    editor_box.set_margin_top(8);

    let lbl_e = form_label();
    lbl_e.add_css_class("section-title");
    editor_box.append(&lbl_e);

    let mut head_e: Option<CheckButton> = None;
    let cur_e = state.borrow().editor.clone();
    for &(pkg, name) in EDITORS {
        let rb = CheckButton::with_label(name);
        if let Some(ref g) = head_e {
            rb.set_group(Some(g));
        } else {
            head_e = Some(rb.clone());
        }
        if pkg == cur_e {
            rb.set_active(true);
        }
        let st = state.clone();
        rb.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().editor = pkg.into();
            }
        });
        if pkg.is_empty() {
            none_rbs.push(rb.clone());
        }
        editor_box.append(&rb);
    }
    inner.append(&editor_box);

    let lbl_g = form_label();
    lbl_g.add_css_class("section-title");
    lbl_g.set_margin_top(8);
    let cb_p = CheckButton::new();
    cb_p.set_active(state.borrow().protonup);
    {
        let st = state.clone();
        cb_p.connect_toggled(move |b| st.borrow_mut().protonup = b.is_active());
    }
    let hint_p = Label::new(None);
    hint_p.add_css_class("muted");
    hint_p.set_halign(Align::Start);
    hint_p.set_xalign(0.0);
    hint_p.set_wrap(true);

    inner.append(&lbl_g);
    inner.append(&cb_p);
    inner.append(&hint_p);

    let scroll = ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&inner));
    body.append(&scroll);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "sw_title"));
        lbl_b.set_text(tr(lang, "sw_browser"));
        lbl_e.set_text(tr(lang, "sw_editor"));
        lbl_g.set_text(tr(lang, "sw_gaming"));
        cb_p.set_label(Some(tr(lang, "sw_protonup")));
        hint_p.set_text(tr(lang, "sw_protonup_hint"));
        for rb in &none_rbs {
            rb.set_label(Some(tr(lang, "sw_none")));
        }
    });

    let on_enter: Rc<dyn Fn()> = {
        let st = state;
        let eb = editor_box;
        Rc::new(move || {
            eb.set_visible(!st.borrow().has_plume());
        })
    };

    Page {
        root,
        retranslate,
        on_enter,
        validate: Rc::new(|_| None),
    }
}

// ─────────────────────────── 10. AdvancedPage (Repos + Kernel) ───────────────────────────

pub fn build_advanced(state: SharedState, kb_mode: &Rc<Cell<bool>>) -> Page {
    let (root, title, body) = page_shell();

    let cb_multi = CheckButton::with_label("multilib");
    cb_multi.set_active(state.borrow().repos.iter().any(|r| r == "multilib"));
    let note = Label::new(None);
    note.add_css_class("muted");
    note.set_halign(Align::Start);
    note.set_xalign(0.0);
    note.set_wrap(true);

    let cb_test = CheckButton::with_label("testing (core-testing + extra-testing)");
    cb_test.set_margin_top(8);
    let cb_mtest = CheckButton::with_label("multilib-testing");
    let warn = Label::new(None);
    warn.add_css_class("muted");
    warn.set_halign(Align::Start);
    warn.set_xalign(0.0);
    warn.set_wrap(true);

    let store_repos = {
        let st = state.clone();
        let c1 = cb_multi.clone();
        let c2 = cb_test.clone();
        let c3 = cb_mtest.clone();
        Rc::new(move || {
            let mut repos = Vec::new();
            if c1.is_active() {
                repos.push("multilib".into());
            }
            if c2.is_active() {
                repos.push("testing".into());
            }
            if c3.is_active() {
                repos.push("multilib-testing".into());
            }
            st.borrow_mut().repos = repos;
        })
    };
    {
        let sr = store_repos.clone();
        cb_multi.connect_toggled(move |_| sr());
    }
    {
        let sr = store_repos.clone();
        cb_test.connect_toggled(move |_| sr());
    }
    {
        let sr = store_repos;
        cb_mtest.connect_toggled(move |_| sr());
    }

    let k_grid = Grid::new();
    k_grid.set_margin_top(14);
    k_grid.set_column_spacing(16);
    k_grid.set_row_spacing(12);

    let l_kern = form_label();
    let kern_combo = Combo::new(340, kb_mode);
    kern_combo.button.set_halign(Align::Start);
    kern_combo.set_items(
        KERNEL_CHOICES
            .iter()
            .map(|(k, ik, _)| ((*k).into(), tr(Lang::Ru, ik).into()))
            .collect(),
    );
    kern_combo.set_selected_data(&state.borrow().kernel, false);

    let kern_note = Label::new(None);
    kern_note.add_css_class("muted");
    kern_note.set_halign(Align::Start);
    kern_note.set_xalign(0.0);
    kern_note.set_wrap(true);

    let update_kern_note: Rc<dyn Fn()> = {
        let st = state.clone();
        let kern_note = kern_note.clone();
        Rc::new(move || {
            let s = st.borrow();
            let lang = s.lang;
            let pkgs = s.kernel_packages().join(" + ");
            kern_note.set_text(&format!(
                "{}\n{}: {pkgs}",
                tr(lang, "kern_note"),
                tr(lang, "kern_pkgs")
            ));
        })
    };

    {
        let st = state;
        let uk = update_kern_note.clone();
        kern_combo.connect_changed(move |_, val| {
            if let Some(v) = val {
                st.borrow_mut().kernel = v;
            }
            uk();
        });
    }

    k_grid.attach(&l_kern, 0, 0, 1, 1);
    k_grid.attach(&kern_combo.button, 1, 0, 1, 1);
    k_grid.attach(&kern_note, 1, 1, 1, 1);

    body.append(&cb_multi);
    body.append(&note);
    body.append(&cb_test);
    body.append(&cb_mtest);
    body.append(&warn);
    body.append(&k_grid);

    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "adv_title"));
        note.set_text(tr(lang, "repo_multilib_note"));
        warn.set_text(&format!("⚠ {}", tr(lang, "repo_testing_warn")));
        l_kern.set_text(tr(lang, "kern_label"));
        let labels: Vec<String> = KERNEL_CHOICES
            .iter()
            .map(|(_, ik, _)| tr(lang, ik).into())
            .collect();
        kern_combo.set_item_labels(&labels);
        update_kern_note();
    });

    Page {
        root,
        retranslate,
        on_enter: Rc::new(|| {}),
        validate: Rc::new(|_| None),
    }
}

// ─────────────────────────── 11. SummaryPage ───────────────────────────

pub fn build_summary(state: SharedState) -> Page {
    let (root, title, body) = page_shell();
    let list = GtkBox::new(Orientation::Vertical, 4);
    let scroll = ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    body.append(&scroll);

    let fill: Rc<dyn Fn()> = {
        let state = state.clone();
        let list = list.clone();
        Rc::new(move || {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let s = state.borrow();
            let l = s.lang;
            let ns = tr(l, "not_set");
            let mut sw = Vec::new();
            if !s.browser.is_empty() {
                sw.push(s.browser.as_str());
            }
            let editor = s.effective_editor();
            if !editor.is_empty() {
                sw.push(editor);
            }
            if s.protonup {
                sw.push("protonup-qt");
            }
            let sw_str = if sw.is_empty() { "—".into() } else { sw.join(", ") };
            let mut repos = s.repos.clone();
            if s.has_plume() {
                repos.push(tr(l, "plume_repo").into());
            }
            let repos_str = if repos.is_empty() {
                "—".into()
            } else {
                repos.join(", ")
            };

            let prof_names = s.profile_names();
            let rows: [(&str, String); 13] = [
                (
                    tr(l, "lang_label"),
                    if l == Lang::Ru { "Русский" } else { "English" }.into(),
                ),
                (
                    tr(l, "username"),
                    if s.username.is_empty() { ns.into() } else { s.username.clone() },
                ),
                (
                    tr(l, "root_password_status"),
                    tr(
                        l,
                        if s.root_password.is_empty() {
                            "root_password_locked"
                        } else {
                            "root_password_set"
                        },
                    )
                    .into(),
                ),
                (
                    tr(l, "hostname"),
                    if s.hostname.is_empty() { ns.into() } else { s.hostname.clone() },
                ),
                (
                    tr(l, "tz_label"),
                    s.timezone.clone().unwrap_or_else(|| ns.into()),
                ),
                (
                    tr(l, "desktop_label"),
                    if s.no_desktop() {
                        tr(l, "no_desktop_summary").into()
                    } else if prof_names.is_empty() {
                        ns.into()
                    } else {
                        prof_names.join(", ")
                    },
                ),
                (tr(l, "gfx_label"), tr(l, &s.gfx).into()),
                (tr(l, "sw_label"), sw_str),
                (tr(l, "repos_label"), repos_str),
                (
                    tr(l, "disk_label"),
                    s.disk_desc().unwrap_or_else(|| ns.into()),
                ),
                (
                    tr(l, "part_label"),
                    if s.part_desc.is_empty() { ns.into() } else { s.part_desc.clone() },
                ),
                (
                    tr(l, "kb_label"),
                    if s.kb_desc.is_empty() { ns.into() } else { s.kb_desc.clone() },
                ),
                (
                    tr(l, "kern_label"),
                    s.kernel_packages().join(" + "),
                ),
            ];

            for (k, v) in rows {
                let row = GtkBox::new(Orientation::Horizontal, 6);
                let lk = Label::new(Some(&format!("{k}:")));
                lk.add_css_class("muted");
                lk.set_halign(Align::Start);
                lk.set_valign(Align::Start);
                let lv = Label::new(Some(&v));
                lv.set_halign(Align::Start);
                lv.set_wrap(true);
                lv.set_xalign(0.0);
                row.append(&lk);
                row.append(&lv);
                list.append(&row);
            }
        })
    };

    let fill_ret = fill.clone();
    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "summary_title"));
        fill_ret();
    });

    Page {
        root,
        retranslate,
        on_enter: fill,
        validate: Rc::new(|_| None),
    }
}

// ─────────────────────────── 12. ProgressPage (поток archinstall) ───────────────────────────

pub struct ProgressHandle {
    pub page: Page,
    pub start_install: Rc<dyn Fn(Installation)>,
    pub is_running: Rc<dyn Fn() -> bool>,
    pub log_view: TextView,
}

const ARCHINSTALL_TAIL_HINTS: &[&str] = &[
    "github.com/archlinux/archinstall",
    "Archinstall experienced the above error",
    "Hint: To upload the log and get a shareable URL",
    "archinstall share-log",
    "/var/log/archinstall",
    // Это конец работы archinstall. Проверка загрузки Ouvert ещё впереди.
    "Installation completed without any errors.",
    "You may reboot when ready.",
];

fn clean_display_line(raw: &str) -> Option<String> {
    let mut line = sys::strip_ansi(raw).trim_end().to_string();
    if line.trim().is_empty() {
        return None;
    }
    if ARCHINSTALL_TAIL_HINTS.iter().any(|h| line.contains(h)) {
        return None;
    }
    // Срезаем хвост прогресс-бара pacman: `[####---] 100%`
    if let Some(pct_pos) = line.rfind('%') {
        if pct_pos + 1 == line.len() {
            if let Some(br_open) = line[..pct_pos].rfind('[') {
                if let Some(br_close_rel) = line[br_open..pct_pos].find(']') {
                    let br_close = br_open + br_close_rel;
                    let inside = &line[br_open + 1..br_close];
                    let bar_chars = inside
                        .chars()
                        .all(|c| matches!(c, '#' | '-' | 'C' | 'c' | 'o' | ' '));
                    let digits = line[br_close + 1..pct_pos].trim();
                    if bar_chars && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                        if digits != "100"
                            || line.contains("B/s")
                            || line.trim_start().starts_with("Total")
                        {
                            return None;
                        }
                        line = line[..br_open].trim_end().to_string();
                    }
                }
            }
        }
    }
    if line.is_empty() { None } else { Some(line) }
}

#[test]
fn ui_does_not_announce_success_before_boot_checks_finish() {
    assert!(clean_display_line("Installation completed without any errors.").is_none());
    assert!(clean_display_line("You may reboot when ready.").is_none());
    for text in ["[ouvert] Итоговая проверка завершена успешно.", "[ouvert] Final verification completed successfully.", "Failed to mount /efi."] {
        assert_eq!(clean_display_line(text).as_deref(), Some(text));
    }
}

fn strip_log_prefix(s: &str) -> &str {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(idx) = rest.find(']') {
            let after = rest[idx + 1..].trim_start();
            if let Some(after_dash) = after.strip_prefix('-') {
                let after_lvl = after_dash.trim_start();
                if let Some(d2) = after_lvl.find('-') {
                    return after_lvl[d2 + 1..].trim_start();
                }
            }
        }
    }
    s
}

pub(crate) fn rebrand_arch(s: &str) -> String {
    let bytes = s.as_bytes();
    let needle = b"Arch Linux";
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0;
    let mut last = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let prev_word = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let next_pos = i + needle.len();
            let next_word = next_pos < bytes.len()
                && (bytes[next_pos].is_ascii_alphanumeric() || bytes[next_pos] == b'_');
            let is_ntp = s[i..].starts_with("Arch Linux and ntp.org");
            if !prev_word && !next_word && !is_ntp {
                out.push_str(&s[last..i]);
                out.push_str("Ouvert Linux");
                i = next_pos;
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&s[last..]);
    out
}

fn detect_stage(plain: &str, lang: Lang) -> Option<String> {
    // `(347/932) installing foo`
    if let Some(rest) = plain.strip_prefix('(') {
        if let Some(close) = rest.find(')') {
            let nums = &rest[..close];
            if let Some((n, m)) = nums.split_once('/') {
                if n.chars().all(|c| c.is_ascii_digit()) && m.chars().all(|c| c.is_ascii_digit()) {
                    let verb = rest[close + 1..].trim_start();
                    if verb.starts_with("installing ")
                        || verb.starts_with("upgrading ")
                        || verb.starts_with("reinstalling ")
                    {
                        return Some(match lang {
                            Lang::Ru => format!("Пакеты: {n} из {m}"),
                            Lang::En => format!("Packages: {n} of {m}"),
                        });
                    }
                }
            }
        }
    }
    if let Some(prof) = plain.strip_prefix("Installing profile ") {
        let p = prof.trim().trim_end_matches('.');
        if !p.is_empty() {
            return Some(match lang {
                Lang::Ru => format!("Окружение: {p}"),
                Lang::En => format!("Installing desktop: {p}"),
            });
        }
    }
    if let Some(idx) = plain.find("Installing packages:") {
        let after = &plain[idx + "Installing packages:".len()..];
        if let (Some(o), Some(c)) = (after.find('['), after.find(']')) {
            if c > o {
                let names: Vec<&str> = after[o + 1..c]
                    .split(',')
                    .map(|x| x.trim().trim_matches('\'').trim_matches('"'))
                    .filter(|x| !x.is_empty())
                    .collect();
                if !names.is_empty() {
                    let mut shown = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
                    if names.len() > 3 {
                        shown.push_str(&format!(" +{}", names.len() - 3));
                    }
                    return Some(match lang {
                        Lang::Ru => format!("Базовая система: {shown}"),
                        Lang::En => format!("Installing: {shown}"),
                    });
                }
            }
        }
    }
    let low = plain.to_ascii_lowercase();
    for (needle, key) in [
        ("fetching", "stage_db"),
        ("device modifications", "stage_disk"),
        ("post-transaction hooks", "stage_hooks"),
        ("executing custom command", "stage_config"),
        ("fstab", "stage_fstab"),
        ("syncing", "stage_sync"),
    ] {
        if low.contains(needle) {
            return Some(tr(lang, key).into());
        }
    }
    None
}

enum StreamEvent {
    Stage(&'static str),
    Chunk(String),
    Done(Result<(), String>),
}

pub fn build_progress(state: SharedState, kb_mode: &Rc<Cell<bool>>) -> ProgressHandle {
    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(28);
    root.set_margin_bottom(20);
    root.set_margin_start(36);
    root.set_margin_end(36);

    let title = Label::new(None);
    title.add_css_class("page-title");
    title.set_halign(Align::Start);

    let elapsed_lbl = Label::new(Some("00:00:00"));
    elapsed_lbl.add_css_class("mono-elapsed");
    elapsed_lbl.set_visible(false);

    let title_row = GtkBox::new(Orientation::Horizontal, 8);
    title_row.append(&title);
    let sp = GtkBox::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    title_row.append(&sp);
    title_row.append(&elapsed_lbl);

    let status = Label::new(None);
    status.set_halign(Align::Start);
    status.set_xalign(0.0);
    status.set_wrap(true);

    let bar = ProgressBar::new();
    bar.set_pulse_step(0.18);
    bar.set_visible(false);

    let stage = Label::new(None);
    stage.add_css_class("muted");
    stage.set_halign(Align::Start);
    stage.set_visible(false);

    let log = TextView::new();
    log.set_editable(false);
    log.set_cursor_visible(false);
    log.set_monospace(true);
    log.set_top_margin(8);
    log.set_bottom_margin(8);
    log.set_left_margin(10);
    log.set_right_margin(10);

    let log_scroll = ScrolledWindow::new();
    log_scroll.add_css_class("log-frame");
    log_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    log_scroll.set_vexpand(true);
    log_scroll.set_child(Some(&log));

    let reboot_btn = Button::new();
    reboot_btn.add_css_class("primary-btn");
    reboot_btn.set_halign(Align::End);
    reboot_btn.set_visible(false);
    attach_kb_focus(&reboot_btn, kb_mode);
    reboot_btn.connect_clicked(|_| {
        let _ = Command::new("systemctl").arg("reboot").spawn();
    });

    root.append(&title_row);
    root.append(&status);
    root.append(&bar);
    root.append(&stage);
    root.append(&log_scroll);
    root.append(&reboot_btn);

    let running = Rc::new(Cell::new(false));

    let start_install: Rc<dyn Fn(Installation)> = {
        let state = state.clone();
        let elapsed_lbl = elapsed_lbl.clone();
        let status = status.clone();
        let bar = bar.clone();
        let stage = stage.clone();
        let log = log.clone();
        let log_scroll = log_scroll.clone();
        let reboot_btn = reboot_btn.clone();
        let running = running.clone();
        Rc::new(move |session: Installation| {
            let lang = state.borrow().lang;
            let log_path = session.log_path.clone();
            status.set_text(tr(lang, "progress_running"));
            stage.set_text(tr(lang, "stage_prepare"));
            stage.set_visible(true);
            bar.set_visible(true);
            elapsed_lbl.set_text("00:00:00");
            elapsed_lbl.set_visible(true);
            running.set(true);

            let started = Instant::now();
            let running_t = running.clone();
            let elapsed_c = elapsed_lbl.clone();
            let bar_p = bar.clone();
            glib::timeout_add_local(Duration::from_millis(200), move || {
                if !running_t.get() {
                    return glib::ControlFlow::Break;
                }
                let secs = started.elapsed().as_secs();
                let h = secs / 3600;
                let m = (secs % 3600) / 60;
                let s = secs % 60;
                elapsed_c.set_text(&format!("{h:02}:{m:02}:{s:02}"));
                bar_p.pulse();
                glib::ControlFlow::Continue
            });

            let (tx, rx) = mpsc::channel::<StreamEvent>();
            thread::spawn(move || {
                let result = session.run(
                    |key| { let _ = tx.send(StreamEvent::Stage(key)); },
                    |text| { let _ = tx.send(StreamEvent::Chunk(text.to_string())); },
                );
                let _ = tx.send(StreamEvent::Done(result));
            });

            let mut dbuf = String::new();
            let mut in_custom_cmd = false;
            let mut last_shown: Option<String> = None;

            let state_ev = state.clone();
            let running_ev = running.clone();
            let bar_ev = bar.clone();
            let stage_ev = stage.clone();
            let status_ev = status.clone();
            let log_ev = log.clone();
            let scroll_ev = log_scroll.clone();
            let reboot_ev = reboot_btn.clone();

            glib::timeout_add_local(Duration::from_millis(40), move || {
                // Ограничиваем работу за кадр даже при длинном выводе pacman.
                for _ in 0..128 {
                    let lang = state_ev.borrow().lang;
                    let ev = match rx.try_recv() {
                        Ok(ev) => ev,
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            StreamEvent::Done(Err(tr(lang, "worker_stopped").into()))
                        }
                    };
                    match ev {
                        StreamEvent::Stage(key) => {
                            stage_ev.set_text(tr(lang, key));
                        }
                        StreamEvent::Chunk(chunk) => {
                            dbuf.push_str(&chunk);
                            // Разбиваем по \r, \n и кодам сдвига строки ESC[nA/B/E/F
                            let mut parts: Vec<String> = Vec::new();
                            let mut start = 0;
                            let bytes = dbuf.as_bytes();
                            let mut i = 0;
                            while i < bytes.len() {
                                if bytes[i] == b'\r' || bytes[i] == b'\n' {
                                    parts.push(dbuf[start..i].to_string());
                                    if bytes[i] == b'\r'
                                        && i + 1 < bytes.len()
                                        && bytes[i + 1] == b'\n'
                                    {
                                        i += 1;
                                    }
                                    i += 1;
                                    start = i;
                                    continue;
                                }
                                if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                                    let mut j = i + 2;
                                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                                        j += 1;
                                    }
                                    if j < bytes.len() && matches!(bytes[j], b'A' | b'B' | b'E' | b'F') {
                                        parts.push(dbuf[start..i].to_string());
                                        i = j + 1;
                                        start = i;
                                        continue;
                                    }
                                }
                                i += 1;
                            }
                            dbuf = dbuf[start..].to_string();

                            let mut append_txt = String::new();
                            for raw in parts {
                                let stripped = sys::strip_ansi(&raw).trim_end().to_string();
                                if in_custom_cmd {
                                    if stripped.ends_with("\" ...") {
                                        in_custom_cmd = false;
                                    }
                                    continue;
                                }
                                let plain = strip_log_prefix(&stripped);
                                if plain.starts_with("Executing custom command \"") {
                                    if !stripped.ends_with("\" ...") {
                                        in_custom_cmd = true;
                                    }
                                    stage_ev.set_text(tr(lang, "stage_config"));
                                    continue;
                                }
                                if let Some(st_txt) = detect_stage(plain, lang) {
                                    stage_ev.set_text(&st_txt);
                                }
                                if let Some(clean) = clean_display_line(&stripped) {
                                    if last_shown.as_deref() != Some(clean.as_str()) {
                                        last_shown = Some(clean.clone());
                                        append_txt.push_str(&rebrand_arch(&clean));
                                        append_txt.push('\n');
                                    }
                                }
                            }
                            if !append_txt.is_empty() {
                                let buf = log_ev.buffer();
                                let mut end = buf.end_iter();
                                buf.insert(&mut end, &append_txt);
                                let vadj = scroll_ev.vadjustment();
                                vadj.set_value(vadj.upper());
                            }
                        }
                        StreamEvent::Done(result) => {
                            if !dbuf.is_empty() {
                                if let Some(clean) = clean_display_line(&dbuf) {
                                    let buf = log_ev.buffer();
                                    let mut end = buf.end_iter();
                                    buf.insert(&mut end, &format!("{}\n", rebrand_arch(&clean)));
                                }
                                dbuf.clear();
                            }
                            running_ev.set(false);
                            bar_ev.set_visible(false);
                            stage_ev.set_visible(false);
                            match result {
                                Ok(()) => status_ev.set_text(tr(lang, "progress_done")),
                                Err(err) => status_ev.set_text(&format!(
                                    "{} {err}\n{}: {}",
                                    tr(lang, "progress_fail"),
                                    tr(lang, "progress_log"),
                                    log_path.display()
                                )),
                            }
                            reboot_ev.set_visible(true);
                            return glib::ControlFlow::Break;
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
        })
    };

    let is_running = {
        let running = running.clone();
        Rc::new(move || running.get())
    };

    let el_ret = elapsed_lbl;
    let rb_ret = reboot_btn;
    let retranslate = Rc::new(move |lang: Lang| {
        title.set_text(tr(lang, "progress_title"));
        el_ret.set_tooltip_text(Some(tr(lang, "progress_elapsed")));
        rb_ret.set_label(tr(lang, "reboot"));
    });

    ProgressHandle {
        page: Page {
            root,
            retranslate,
            on_enter: Rc::new(|| {}),
            validate: Rc::new(|_| None),
        },
        start_install,
        is_running,
        log_view: log,
    }
}
