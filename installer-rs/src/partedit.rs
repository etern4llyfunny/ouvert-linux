use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Entry, Grid, Label, Orientation, PolicyType, ScrolledWindow,
};

use crate::diskmap::{self, DiskContext, ItemKind, MapItem};
use crate::i18n::tr;
use crate::partops;
use crate::state::{DiskInfo, Lang};
use crate::sys;
use crate::widgets::{attach_kb_focus, Combo, OverlayHost};

const FS_CHOICES: &[(&str, &str)] = &[
    ("ext4", "ext4"),
    ("fat32", "fat32 (EFI / флешки)"),
    ("btrfs", "btrfs"),
    ("xfs", "xfs"),
    ("f2fs", "f2fs"),
    ("linux-swap", "swap"),
    ("", ""),
];

const COL_WIDTHS: [i32; 6] = [36, 92, 92, 82, 110, 108];

struct EditorState {
    items: Vec<MapItem>,
    ctx: DiskContext,
    selected: Option<usize>,
    can_write: bool,
    why_ro: String,
    fs_whole: String,
    row_buttons: Vec<Button>,
}

/// Открывает внутриоконный модальный редактор разделов (partedit.py) и вызывает `on_closed()` при закрытии.
pub fn open_partition_editor(
    target: DiskInfo,
    lang: Lang,
    overlay: OverlayHost,
    on_closed: Rc<dyn Fn()>,
) {
    let disk = target.path.clone();
    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("overlay-dialog");
    card.set_size_request(860, 480);

    let title_str = match lang {
        Lang::Ru => format!("Разделы диска {disk}"),
        Lang::En => format!("Partitions of {disk}"),
    };
    let title = Label::new(Some(&title_str));
    title.add_css_class("dialog-title");
    title.set_halign(Align::Start);

    let stand = Label::new(None);
    stand.add_css_class("warning-text");
    stand.set_halign(Align::Start);
    stand.set_visible(false);

    let hint = Label::new(Some(tr(lang, "pe_hint")));
    hint.add_css_class("muted");
    hint.set_halign(Align::Start);
    hint.set_wrap(true);
    hint.set_xalign(0.0);

    // Таблица разделов
    let table_frame = GtkBox::new(Orientation::Vertical, 0);
    table_frame.add_css_class("part-table-box");
    table_frame.set_vexpand(true);

    let hdr = GtkBox::new(Orientation::Horizontal, 8);
    hdr.add_css_class("part-table-header");
    let col_keys = [
        "pe_col_num",
        "pe_col_start",
        "pe_col_size",
        "pe_col_fs",
        "pe_col_name",
        "pe_col_flags",
        "pe_col_what",
    ];
    for (idx, k) in col_keys.iter().enumerate() {
        let l = Label::new(Some(tr(lang, k)));
        l.set_xalign(0.0);
        l.add_css_class("muted");
        if idx < COL_WIDTHS.len() {
            l.set_size_request(COL_WIDTHS[idx], -1);
        } else {
            l.set_hexpand(true);
        }
        hdr.append(&l);
    }
    table_frame.append(&hdr);

    let rows_box = GtkBox::new(Orientation::Vertical, 0);
    let scroll = ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&rows_box));
    table_frame.append(&scroll);

    let status = Label::new(None);
    status.set_halign(Align::Start);
    status.set_wrap(true);
    status.set_xalign(0.0);

    let btn_del = Button::with_label(tr(lang, "pe_delete"));
    let btn_new = Button::with_label(tr(lang, "pe_create"));
    let btn_label = Button::with_label(tr(lang, "pe_mklabel_btn"));
    btn_label.set_sensitive(false);
    let btn_reload = Button::with_label(tr(lang, "refresh"));
    let btn_close = Button::with_label(tr(lang, "pe_close"));
    btn_close.add_css_class("primary-btn");

    for b in [&btn_del, &btn_new, &btn_label, &btn_reload, &btn_close] {
        attach_kb_focus(b, &overlay.kb_mode);
    }

    let act_row = GtkBox::new(Orientation::Horizontal, 8);
    act_row.append(&btn_del);
    act_row.append(&btn_new);
    act_row.append(&btn_label);
    let sp = GtkBox::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    act_row.append(&sp);
    act_row.append(&btn_reload);
    act_row.append(&btn_close);

    card.append(&title);
    card.append(&stand);
    card.append(&hint);
    card.append(&table_frame);
    card.append(&status);
    card.append(&act_row);

    let st = Rc::new(RefCell::new(EditorState {
        items: Vec::new(),
        ctx: DiskContext::default(),
        selected: None,
        can_write: false,
        why_ro: String::new(),
        fs_whole: String::new(),
        row_buttons: Vec::new(),
    }));

    let set_status = {
        let status = status.clone();
        Rc::new(move |msg: &str, style: &str| {
            for cls in ["muted", "warning-text", "teal-text"] {
                status.remove_css_class(cls);
            }
            status.add_css_class(style);
            status.set_text(msg);
        })
    };

    let sync_selection: Rc<dyn Fn()> = {
        let st = st.clone();
        let btn_del = btn_del.clone();
        let btn_new = btn_new.clone();
        let set_status = set_status.clone();
        Rc::new(move || {
            let s = st.borrow();
            for (idx, b) in s.row_buttons.iter().enumerate() {
                if s.selected == Some(idx) {
                    b.add_css_class("part-row-selected");
                } else {
                    b.remove_css_class("part-row-selected");
                }
            }
            let cur = s.selected.and_then(|i| s.items.get(i));

            if !s.can_write {
                let tip = match lang {
                    Lang::Ru => format!("Изменять разделы нельзя: {}", s.why_ro),
                    Lang::En => format!("Editing is not possible: {}", s.why_ro),
                };
                btn_del.set_sensitive(false);
                btn_del.set_tooltip_text(Some(&tip));
                btn_new.set_sensitive(false);
                btn_new.set_tooltip_text(Some(&tip));
            } else {
                let is_part = cur.is_some_and(|i| i.kind == ItemKind::Part);
                let is_free = cur.is_some_and(|i| i.kind == ItemKind::Free);
                let (can_del, why_del) = cur
                    .filter(|i| i.kind == ItemKind::Part)
                    .map(|i| diskmap::can_delete(i, &s.ctx))
                    .unwrap_or((false, ""));
                btn_del.set_sensitive(can_del);
                if can_del {
                    btn_del.set_tooltip_text(None);
                } else if is_part {
                    let t = match lang {
                        Lang::Ru => format!("Удалять нельзя: {why_del}"),
                        Lang::En => format!("Cannot delete: {why_del}"),
                    };
                    btn_del.set_tooltip_text(Some(&t));
                } else {
                    btn_del.set_tooltip_text(Some(tr(lang, "pe_pick_part")));
                }

                btn_new.set_sensitive(is_free);
                btn_new.set_tooltip_text(if is_free {
                    None
                } else {
                    Some(tr(lang, "pe_pick_free"))
                });
            }

            match cur {
                None => set_status(tr(lang, "pe_select"), "muted"),
                Some(it) if it.kind == ItemKind::Free => {
                    set_status(tr(lang, "pe_can_create"), "muted");
                }
                Some(it) => {
                    let (ok, why) = diskmap::can_delete(it, &s.ctx);
                    if ok {
                        set_status(tr(lang, "pe_can_delete"), "muted");
                    } else {
                        let msg = match lang {
                            Lang::Ru => format!("Удалять нельзя: {why}"),
                            Lang::En => format!("Cannot delete: {why}"),
                        };
                        set_status(&msg, "warning-text");
                    }
                }
            }
        })
    };

    let reload: Rc<dyn Fn()> = {
        let target = target.clone();
        let disk = disk.clone();
        let st = st.clone();
        let stand = stand.clone();
        let hint = hint.clone();
        let rows_box = rows_box.clone();
        let btn_del = btn_del.clone();
        let btn_new = btn_new.clone();
        let btn_label = btn_label.clone();
        let set_status = set_status.clone();
        let sync_selection = sync_selection.clone();
        Rc::new(move || {
            let gate = partops::require_gate(&target, lang);
            let can_write = gate.is_ok();
            let why_ro = gate.err().unwrap_or_default();
            let (m, ctx, sample) = diskmap::read_all(&disk);

            while let Some(c) = rows_box.first_child() {
                rows_box.remove(&c);
            }

            if let Some(ref smp) = sample {
                let txt = match lang {
                    Lang::Ru => format!("СТЕНД: данные из файла {smp}, а НЕ с реального диска"),
                    Lang::En => format!("TEST DATA: read from {smp}, NOT from a real disk"),
                };
                stand.set_text(&txt);
                stand.set_visible(true);
            } else {
                stand.set_visible(false);
            }

            {
                let mut s = st.borrow_mut();
                s.can_write = can_write;
                s.why_ro = why_ro.clone();
                s.fs_whole.clear();
                s.selected = None;
                s.row_buttons.clear();
            }

            let Some(ref dhead) = m.disk else {
                st.borrow_mut().items.clear();
                btn_del.set_sensitive(false);
                btn_new.set_sensitive(false);
                btn_label.set_sensitive(false);
                set_status(tr(lang, "pe_no_data"), "warning-text");
                return;
            };

            let table = dhead.table.as_str();
            if table == "loop" {
                let fsw = m
                    .items
                    .iter()
                    .find(|i| i.kind == ItemKind::Part && !i.fstype.is_empty())
                    .map(|i| i.fstype.clone())
                    .unwrap_or_else(|| "?".into());
                st.borrow_mut().fs_whole = fsw;
            }

            if table.is_empty() || table == "unknown" || table == "loop" {
                let fsw = st.borrow().fs_whole.clone();
                st.borrow_mut().items.clear();
                hint.set_text(tr(
                    lang,
                    if !fsw.is_empty() {
                        "pe_hint_nolabel_fs"
                    } else {
                        "pe_hint_nolabel"
                    },
                ));
                btn_del.set_sensitive(false);
                btn_new.set_sensitive(false);
                btn_label.set_sensitive(can_write);
                btn_label.set_tooltip_text(if can_write { None } else { Some(&why_ro) });
                let msg = if !fsw.is_empty() {
                    match lang {
                        Lang::Ru => format!(
                            "На диске {disk} нет таблицы разделов, но есть файловая система {fsw} — она занимает весь диск целиком.\nЧтобы поставить сюда систему, нужна таблица разделов, и все данные с диска при этом пропадут."
                        ),
                        Lang::En => format!(
                            "Disk {disk} has no partition table, but holds a {fsw} filesystem spanning the whole device.\nCreating a partition table will destroy everything on the disk."
                        ),
                    }
                } else {
                    match lang {
                        Lang::Ru => format!(
                            "На диске {disk} не распознана таблица разделов.\nНажмите «Создать таблицу разделов», и появится место под первый раздел."
                        ),
                        Lang::En => format!(
                            "No partition table was recognized on {disk}.\nPress “Create partition table” to get free space."
                        ),
                    }
                };
                set_status(&msg, "warning-text");
                return;
            }

            btn_label.set_sensitive(false);
            let vis = diskmap::visible_items(&m);
            let has_part = vis.iter().any(|i| i.kind == ItemKind::Part);
            hint.set_text(tr(lang, if has_part { "pe_hint" } else { "pe_hint_empty" }));

            let mut btns = Vec::with_capacity(vis.len());
            for (r_idx, it) in vis.iter().enumerate() {
                let free = it.kind == ItemKind::Free;
                let mut what = diskmap::describe(it, &ctx);
                if !it.mounted.is_empty() {
                    let m_txt = match lang {
                        Lang::Ru => format!("примонтирован: {}", it.mounted),
                        Lang::En => format!("mounted at: {}", it.mounted),
                    };
                    what.push_str("  ·  ");
                    what.push_str(&m_txt);
                }
                let blocked = !diskmap::can_delete(it, &ctx).0;
                let cells = [
                    if free {
                        "—".to_string()
                    } else {
                        it.number.map(|n| n.to_string()).unwrap_or_default()
                    },
                    diskmap::human(it.start),
                    diskmap::human(it.size),
                    if free {
                        "—".into()
                    } else if it.fstype.is_empty() {
                        "—".into()
                    } else {
                        it.fstype.clone()
                    },
                    it.name.clone(),
                    it.flags.join(", "),
                    what,
                ];

                let rb = Button::new();
                rb.add_css_class("part-row");
                let rbox = GtkBox::new(Orientation::Horizontal, 8);
                for (c_idx, text) in cells.iter().enumerate() {
                    let l = Label::new(Some(text));
                    l.set_xalign(0.0);
                    l.set_ellipsize(EllipsizeMode::End);
                    if free {
                        l.add_css_class("teal-text");
                    } else if blocked && c_idx == 6 {
                        l.add_css_class("warning-text");
                    }
                    if c_idx < COL_WIDTHS.len() {
                        l.set_size_request(COL_WIDTHS[c_idx], -1);
                    } else {
                        l.set_hexpand(true);
                    }
                    rbox.append(&l);
                }
                rb.set_child(Some(&rbox));

                let st_cl = st.clone();
                let sync_cl = sync_selection.clone();
                rb.connect_clicked(move |_| {
                    st_cl.borrow_mut().selected = Some(r_idx);
                    sync_cl();
                });

                rows_box.append(&rb);
                btns.push(rb);
            }

            {
                let mut s = st.borrow_mut();
                s.items = vis;
                s.ctx = ctx;
                s.row_buttons = btns;
            }
            sync_selection();
        })
    };

    // Обновить
    {
        let rl = reload.clone();
        btn_reload.connect_clicked(move |_| rl());
    }

    // Создать таблицу разделов (mklabel)
    {
        let st = st.clone();
        let target = target.clone();
        let overlay_c = overlay.clone();
        let reload_c = reload.clone();
        let set_status_c = set_status.clone();
        btn_label.connect_clicked(move |_| {
            let (can_w, why_ro, fsw) = {
                let s = st.borrow();
                (s.can_write, s.why_ro.clone(), s.fs_whole.clone())
            };
            if !can_w {
                let msg = match lang {
                    Lang::Ru => format!("Изменять разделы нельзя: {why_ro}"),
                    Lang::En => format!("Editing is not possible: {why_ro}"),
                };
                overlay_c.say(tr(lang, "pe_err_title"), &msg, tr(lang, "ok"));
                return;
            }
            let uefi = sys::is_uefi();
            let table = if uefi { "gpt" } else { "msdos" };
            let shown = if uefi { "GPT" } else { "MBR" };
            let body = if !fsw.is_empty() {
                match lang {
                    Lang::Ru => format!(
                        "На диске {disk} будет создана таблица разделов {shown}.\n\nВНИМАНИЕ: сейчас на диске лежит файловая система {fsw}, записанная прямо на устройство. Все данные на ней пропадут безвозвратно."
                    ),
                    Lang::En => format!(
                        "A partition table ({shown}) will be created on {disk}.\n\nWARNING: the disk currently holds a {fsw} filesystem written straight onto the device. All data on it will be lost for good."
                    ),
                }
            } else {
                match lang {
                    Lang::Ru => format!(
                        "На диске {disk} будет создана таблица разделов {shown}.\n\nУстановщик не распознал существующую разметку. Данные на диске могут быть потеряны."
                    ),
                    Lang::En => format!(
                        "A partition table ({shown}) will be created on {disk}.\n\nExisting partitions could not be identified. Data on the disk may be lost."
                    ),
                }
            };
            let target = target.clone();
            let ov2 = overlay_c.clone();
            let rl2 = reload_c.clone();
            let ss2 = set_status_c.clone();
            overlay_c.confirm(
                tr(lang, "pe_mklabel_title"),
                &body,
                tr(lang, "pe_mklabel_yes"),
                tr(lang, "pe_cancel"),
                true,
                move |yes| {
                    if !yes {
                        return;
                    }
                    match partops::mklabel(&target, table, &fsw, lang) {
                        Ok(msg) => {
                            diskmap::forget();
                            rl2();
                            ss2(&msg, "teal-text");
                        }
                        Err(e) => {
                            rl2();
                            ov2.say(tr(lang, "pe_err_title"), &e, tr(lang, "ok"));
                        }
                    }
                },
            );
        });
    }

    // Удалить раздел
    {
        let st = st.clone();
        let target = target.clone();
        let overlay_c = overlay.clone();
        let reload_c = reload.clone();
        let set_status_c = set_status.clone();
        btn_del.connect_clicked(move |_| {
            let Some((expected, label, ok, why)) = ({
                let s = st.borrow();
                s.selected.and_then(|i| s.items.get(i)).and_then(|it| {
                    if it.kind != ItemKind::Part {
                        return None;
                    }
                    let (ok, why) = diskmap::can_delete(it, &s.ctx);
                    let lbl = format!(
                        "{} — {}, {}",
                        it.path.as_deref().unwrap_or("?"),
                        diskmap::human(it.size),
                        diskmap::describe(it, &s.ctx)
                    );
                    Some((it.clone(), lbl, ok, why))
                })
            }) else {
                return;
            };
            if !ok {
                let msg = match lang {
                    Lang::Ru => format!("Удалять нельзя: {why}"),
                    Lang::En => format!("Cannot delete: {why}"),
                };
                overlay_c.say(tr(lang, "pe_err_title"), &msg, tr(lang, "ok"));
                return;
            }
            let ask = match lang {
                Lang::Ru => format!(
                    "Будет удалён:\n\n{label}\n\nВсе данные на нём пропадут безвозвратно.\nОтменить это действие уже нельзя."
                ),
                Lang::En => format!(
                    "About to delete:\n\n{label}\n\nAll data on it will be lost for good.\nThis cannot be undone."
                ),
            };
            let target = target.clone();
            let ov2 = overlay_c.clone();
            let rl2 = reload_c.clone();
            let ss2 = set_status_c.clone();
            overlay_c.confirm(
                tr(lang, "pe_confirm_title"),
                &ask,
                tr(lang, "pe_confirm_yes"),
                tr(lang, "pe_cancel"),
                true,
                move |yes| {
                    if !yes {
                        return;
                    }
                    match partops::delete(&target, &expected, lang) {
                        Ok(gone) => {
                            diskmap::forget();
                            rl2();
                            let done = match lang {
                                Lang::Ru => format!("Раздел удалён: {gone}"),
                                Lang::En => format!("Partition deleted: {gone}"),
                            };
                            ss2(&done, "teal-text");
                        }
                        Err(e) => {
                            diskmap::forget();
                            rl2();
                            ov2.say(tr(lang, "pe_err_title"), &e, tr(lang, "ok"));
                        }
                    }
                },
            );
        });
    }

    // Создать раздел
    {
        let st = st.clone();
        let target = target.clone();
        let overlay_c = overlay.clone();
        let reload_c = reload.clone();
        let set_status_c = set_status;
        btn_new.connect_clicked(move |_| {
            let free_item = {
                let s = st.borrow();
                s.selected
                    .and_then(|i| s.items.get(i))
                    .filter(|it| it.kind == ItemKind::Free)
                    .cloned()
            };
            let Some(free_item) = free_item else { return };
            let target = target.clone();
            let ov2 = overlay_c.clone();
            let rl2 = reload_c.clone();
            let ss2 = set_status_c.clone();
            open_create_dialog(free_item, lang, overlay_c.clone(), move |start, size, fs| {
                let fs_opt = if fs.is_empty() { None } else { Some(fs.as_str()) };
                match partops::create(&target, start, start.saturating_add(size - 1), fs_opt, lang) {
                    Ok(path) => {
                        diskmap::forget();
                        rl2();
                        let done = match lang {
                            Lang::Ru => format!("Раздел создан: {path}"),
                            Lang::En => format!("Partition created: {path}"),
                        };
                        ss2(&done, "teal-text");
                    }
                    Err(e) => {
                        diskmap::forget();
                        rl2();
                        ov2.say(tr(lang, "pe_err_title"), &e, tr(lang, "ok"));
                    }
                }
            });
        });
    }

    reload();

    let close_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let do_close: Rc<dyn Fn()> = {
        let cs = close_slot.clone();
        Rc::new(move || {
            if let Some(ref c) = *cs.borrow() {
                c();
            }
            on_closed();
        })
    };
    let close = overlay.push_card(&card, Some(do_close.clone()));
    *close_slot.borrow_mut() = Some(close);

    btn_close.connect_clicked(move |_| do_close());
    btn_close.grab_focus();
}

fn open_create_dialog(
    free_item: MapItem,
    lang: Lang,
    overlay: OverlayHost,
    on_accept: impl FnOnce(u64, u64, String) + 'static,
) {
    let (start, avail) = partops::eff_range(&free_item);

    let card = GtkBox::new(Orientation::Vertical, 12);
    card.add_css_class("overlay-dialog");
    card.set_size_request(460, -1);

    let title = Label::new(Some(tr(lang, "pe_new_title")));
    title.add_css_class("dialog-title");
    title.set_halign(Align::Start);

    let avail_txt = match lang {
        Lang::Ru => format!("Свободно в этом месте: {}", diskmap::human(avail)),
        Lang::En => format!("Free here: {}", diskmap::human(avail)),
    };
    let avail_lbl = Label::new(Some(&avail_txt));
    avail_lbl.add_css_class("teal-text");
    avail_lbl.set_halign(Align::Start);

    let grid = Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(14);

    let l_sz = Label::new(Some(tr(lang, "pe_new_size")));
    l_sz.set_halign(Align::Start);
    let ed_size = Entry::new();
    ed_size.set_placeholder_text(Some(tr(lang, "pe_new_size_ph")));
    ed_size.set_hexpand(true);

    let l_fs = Label::new(Some(tr(lang, "pe_new_fs")));
    l_fs.set_halign(Align::Start);
    let cb_fs = Combo::new(260, &overlay.kb_mode);
    let fs_items: Vec<(String, String)> = FS_CHOICES
        .iter()
        .map(|(k, lbl)| {
            let shown = if k.is_empty() {
                tr(lang, "pe_new_fs_none").to_string()
            } else {
                (*lbl).to_string()
            };
            ((*k).to_string(), shown)
        })
        .collect();
    cb_fs.set_items(fs_items);
    cb_fs.set_selected_index(Some(0), false);

    grid.attach(&l_sz, 0, 0, 1, 1);
    grid.attach(&ed_size, 1, 0, 1, 1);
    grid.attach(&l_fs, 0, 1, 1, 1);
    grid.attach(&cb_fs.button, 1, 1, 1, 1);

    let note = Label::new(Some(tr(lang, "pe_new_note")));
    note.add_css_class("muted");
    note.set_halign(Align::Start);
    note.set_wrap(true);
    note.set_xalign(0.0);

    let err = Label::new(None);
    err.add_css_class("warning-text");
    err.set_halign(Align::Start);
    err.set_wrap(true);
    err.set_xalign(0.0);
    err.set_visible(false);

    let btn_row = GtkBox::new(Orientation::Horizontal, 10);
    btn_row.set_halign(Align::End);
    let btn_cancel = Button::with_label(tr(lang, "pe_cancel"));
    let btn_ok = Button::with_label(tr(lang, "pe_new_ok"));
    btn_ok.add_css_class("primary-btn");
    attach_kb_focus(&btn_cancel, &overlay.kb_mode);
    attach_kb_focus(&btn_ok, &overlay.kb_mode);
    btn_row.append(&btn_cancel);
    btn_row.append(&btn_ok);

    card.append(&title);
    card.append(&avail_lbl);
    card.append(&grid);
    card.append(&note);
    card.append(&err);
    card.append(&btn_row);

    let done = Rc::new(Cell::new(false));
    let cb = Rc::new(RefCell::new(Some(
        Box::new(on_accept) as Box<dyn FnOnce(u64, u64, String)>
    )));
    let close_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let cancel_fn: Rc<dyn Fn()> = {
        let cs = close_slot.clone();
        let done = done.clone();
        Rc::new(move || {
            if done.get() {
                return;
            }
            done.set(true);
            if let Some(ref c) = *cs.borrow() {
                c();
            }
        })
    };

    let close = overlay.push_card(&card, Some(cancel_fn.clone()));
    *close_slot.borrow_mut() = Some(close.clone());

    btn_cancel.connect_clicked(move |_| cancel_fn());

    let ed_size_c = ed_size.clone();
    btn_ok.connect_clicked(move |_| {
        if done.get() {
            return;
        }
        let raw = ed_size_c.text().trim().to_string();
        let size = if !raw.is_empty() {
            let Some(parsed) = partops::parse_size(&raw) else {
                let m = match lang {
                    Lang::Ru => format!("Не удалось распознать размер «{raw}». Примеры: 512M, 40G, 1.5G."),
                    Lang::En => format!("Cannot read the size “{raw}”. Examples: 512M, 40G, 1.5G."),
                };
                err.set_text(&m);
                err.set_visible(true);
                return;
            };
            if parsed > avail.saturating_add(partops::SLACK) {
                let m = match lang {
                    Lang::Ru => format!("Это больше, чем свободно здесь ({}).", diskmap::human(avail)),
                    Lang::En => format!("That is more than the free space here ({}).", diskmap::human(avail)),
                };
                err.set_text(&m);
                err.set_visible(true);
                return;
            }
            parsed.min(avail)
        } else {
            avail
        };
        if size < partops::MIN_CREATE {
            let m = match lang {
                Lang::Ru => format!("Слишком мало — нужно хотя бы {}.", diskmap::human(partops::MIN_CREATE)),
                Lang::En => format!("Too small — at least {} is needed.", diskmap::human(partops::MIN_CREATE)),
            };
            err.set_text(&m);
            err.set_visible(true);
            return;
        }
        let fs = cb_fs.selected_data().unwrap_or_default();
        done.set(true);
        close();
        if let Some(f) = cb.borrow_mut().take() {
            f(start, size, fs);
        }
    });

    ed_size.grab_focus();
}
