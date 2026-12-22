use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk::Key;
use gtk4::glib;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerFocus, EventControllerKey,
    GestureClick, Label, Orientation, Overlay, PolicyType, Popover, PositionType, ScrolledWindow,
    Widget,
};

/// Включает класс `.kbfocus` у кнопки только при фокусе с клавиатуры (Tab/Shift+Tab), Патч 71.
pub fn attach_kb_focus(btn: &Button, kb_mode: &Rc<Cell<bool>>) {
    let foc = EventControllerFocus::new();
    let b_in = btn.clone();
    let km = kb_mode.clone();
    foc.connect_enter(move |_| {
        if km.get() {
            b_in.add_css_class("kbfocus");
        } else {
            b_in.remove_css_class("kbfocus");
        }
    });
    let b_out = btn.clone();
    foc.connect_leave(move |_| {
        b_out.remove_css_class("kbfocus");
    });
    btn.add_controller(foc);

    let click = GestureClick::new();
    click.set_button(0);
    let b_cl = btn.clone();
    let km_cl = kb_mode.clone();
    click.connect_pressed(move |_, _, _, _| {
        km_cl.set(false);
        b_cl.remove_css_class("kbfocus");
    });
    btn.add_controller(click);
}

// ─────────────────────────── QGroupBox 1-в-1 ───────────────────────────

pub struct TitledGroupBox {
    pub widget: Overlay,
    pub body: GtkBox,
    pub title: Label,
}

impl TitledGroupBox {
    pub fn new() -> Self {
        let overlay = Overlay::new();
        let frame = GtkBox::new(Orientation::Vertical, 6);
        frame.add_css_class("group-frame");
        overlay.set_child(Some(&frame));

        let title = Label::new(None);
        title.add_css_class("group-title");
        title.set_halign(Align::Start);
        title.set_valign(Align::Start);
        title.set_can_target(false);
        overlay.add_overlay(&title);
        overlay.set_measure_overlay(&title, false);

        Self {
            widget: overlay,
            body: frame,
            title,
        }
    }

    pub fn set_title(&self, text: &str) {
        self.title.set_text(text);
    }
}

// ─────────────────────────── Кастомный Combo с плейсхолдером ───────────────────────────

struct ComboData {
    /// (значение data, отображаемая строка)
    items: Vec<(String, String)>,
    selected: Option<usize>,
    placeholder: String,
    callbacks: Vec<Box<dyn Fn(Option<usize>, Option<String>)>>,
}

pub struct Combo {
    pub button: Button,
    label: Label,
    pop: Popover,
    list_box: GtkBox,
    width: i32,
    data: RefCell<ComboData>,
}

#[allow(dead_code)]
impl Combo {
    pub fn new(width: i32, kb_mode: &Rc<Cell<bool>>) -> Rc<Self> {
        let button = Button::new();
        button.add_css_class("combo-btn");
        if width > 0 {
            button.set_size_request(width, -1);
        }
        attach_kb_focus(&button, kb_mode);

        let row = GtkBox::new(Orientation::Horizontal, 8);
        let label = Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(EllipsizeMode::End);

        let arrow = DrawingArea::new();
        arrow.set_content_width(12);
        arrow.set_content_height(12);
        arrow.set_valign(Align::Center);
        arrow.set_draw_func(|_, cr, w, h| {
            let cx = w as f64 * 0.5;
            let cy = h as f64 * 0.5;
            cr.set_source_rgb(0x93 as f64 / 255.0, 0xA2 as f64 / 255.0, 0xB1 as f64 / 255.0);
            cr.set_line_width(1.6);
            cr.move_to(cx - 4.0, cy - 2.0);
            cr.line_to(cx, cy + 2.5);
            cr.line_to(cx + 4.0, cy - 2.0);
            let _ = cr.stroke();
        });

        row.append(&label);
        row.append(&arrow);
        button.set_child(Some(&row));
        // Не даём внутреннему label.hexpand(true) растягивать саму кнопку;
        // вызывающий код включает hexpand на button явно (например, net_combo).
        button.set_hexpand(false);

        let pop = Popover::new();
        pop.set_parent(&button);
        pop.set_has_arrow(false);
        pop.set_position(PositionType::Bottom);
        pop.set_autohide(true);

        let list_box = GtkBox::new(Orientation::Vertical, 2);
        let scroll = ScrolledWindow::new();
        scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        scroll.set_propagate_natural_width(true);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(260);
        scroll.set_child(Some(&list_box));
        pop.set_child(Some(&scroll));

        button.connect_destroy({
            let pop = pop.clone();
            move |_| pop.unparent()
        });

        {
            let btn_c = button.clone();
            pop.connect_closed(move |_| {
                btn_c.remove_css_class("combo-open");
            });
        }

        let this = Rc::new(Self {
            button: button.clone(),
            label,
            pop,
            list_box,
            width,
            data: RefCell::new(ComboData {
                items: Vec::new(),
                selected: None,
                placeholder: String::new(),
                callbacks: Vec::new(),
            }),
        });

        let weak = Rc::downgrade(&this);
        button.connect_clicked(move |b| {
            let Some(me) = weak.upgrade() else { return };
            if me.data.borrow().items.is_empty() {
                return;
            }
            me.rebuild_popup(&weak);
            let w = b.width().max(me.width).max(140);
            me.list_box.set_size_request((w - 14).max(120), -1);
            me.pop.set_size_request(w, -1);
            b.add_css_class("combo-open");
            me.pop.popup();
        });

        this.refresh_button_label();
        this
    }

    fn rebuild_popup(&self, weak: &std::rc::Weak<Self>) {
        while let Some(c) = self.list_box.first_child() {
            self.list_box.remove(&c);
        }
        let d = self.data.borrow();
        let sel = d.selected;
        for (idx, (_, text)) in d.items.iter().enumerate() {
            let ib = Button::with_label(text);
            ib.add_css_class("combo-item");
            if sel == Some(idx) {
                ib.add_css_class("combo-item-active");
            }
            if let Some(lbl) = ib.child().and_then(|c| c.downcast::<Label>().ok()) {
                lbl.set_xalign(0.0);
            }
            let wk = weak.clone();
            ib.connect_clicked(move |_| {
                if let Some(me) = wk.upgrade() {
                    me.pop.popdown();
                    me.set_selected_index(Some(idx), true);
                }
            });
            self.list_box.append(&ib);
        }
    }

    fn refresh_button_label(&self) {
        let d = self.data.borrow();
        match d.selected.and_then(|i| d.items.get(i)) {
            Some((_, text)) => {
                self.label.remove_css_class("combo-placeholder");
                self.label.set_text(text);
            }
            None => {
                self.label.add_css_class("combo-placeholder");
                self.label.set_text(&d.placeholder);
            }
        }
    }

    pub fn set_placeholder(&self, text: &str) {
        self.data.borrow_mut().placeholder = text.to_string();
        self.refresh_button_label();
    }

    pub fn set_items(&self, items: Vec<(String, String)>) {
        {
            let mut d = self.data.borrow_mut();
            d.items = items;
            if let Some(i) = d.selected {
                if i >= d.items.len() {
                    d.selected = None;
                }
            }
        }
        self.refresh_button_label();
    }

    pub fn set_item_labels(&self, labels: &[String]) {
        {
            let mut d = self.data.borrow_mut();
            for ((_, cur_lbl), new_lbl) in d.items.iter_mut().zip(labels.iter()) {
                *cur_lbl = new_lbl.clone();
            }
        }
        self.refresh_button_label();
    }

    pub fn count(&self) -> usize {
        self.data.borrow().items.len()
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.data.borrow().selected
    }

    pub fn selected_data(&self) -> Option<String> {
        let d = self.data.borrow();
        d.selected.and_then(|i| d.items.get(i).map(|(v, _)| v.clone()))
    }

    pub fn selected_label(&self) -> Option<String> {
        let d = self.data.borrow();
        d.selected.and_then(|i| d.items.get(i).map(|(_, l)| l.clone()))
    }

    pub fn set_selected_index(&self, idx: Option<usize>, notify: bool) {
        let val = {
            let mut d = self.data.borrow_mut();
            let valid = idx.filter(|&i| i < d.items.len());
            d.selected = valid;
            valid.and_then(|i| d.items.get(i).map(|(v, _)| v.clone()))
        };
        self.refresh_button_label();
        if notify {
            let d = self.data.borrow();
            let sel = d.selected;
            // Собираем ссылки на замыкания без удержания RefMut
            let ptrs: Vec<*const dyn Fn(Option<usize>, Option<String>)> =
                d.callbacks.iter().map(|b| &**b as *const _).collect();
            drop(d);
            for p in ptrs {
                unsafe { (&*p)(sel, val.clone()) };
            }
        }
    }

    pub fn set_selected_data(&self, target: &str, notify: bool) {
        let pos = self
            .data
            .borrow()
            .items
            .iter()
            .position(|(v, _)| v == target);
        self.set_selected_index(pos, notify);
    }

    pub fn set_sensitive(&self, en: bool) {
        self.button.set_sensitive(en);
    }

    pub fn connect_changed(&self, f: impl Fn(Option<usize>, Option<String>) + 'static) {
        self.data.borrow_mut().callbacks.push(Box::new(f));
    }
}

// ─────────────────────────── Внутриоконные диалоги (overlay.py) ───────────────────────────

use crate::MonitorArea;

#[derive(Clone)]
pub struct OverlayHost {
    overlay: Overlay,
    base_panel: Widget,
    stack: Rc<RefCell<Vec<(GtkBox, GtkBox)>>>,
    target_area: Rc<Cell<MonitorArea>>,
    pub kb_mode: Rc<Cell<bool>>,
}

impl OverlayHost {
    pub fn new(
        overlay: Overlay,
        base_panel: impl IsA<Widget>,
        kb_mode: Rc<Cell<bool>>,
        target_area: Rc<Cell<MonitorArea>>,
    ) -> Self {
        Self {
            overlay,
            base_panel: base_panel.upcast(),
            stack: Rc::new(RefCell::new(Vec::new())),
            target_area,
            kb_mode,
        }
    }

    /// Пересчитывает положение открытых диалогов при смене монитора / размера окна.
    pub fn relayout(&self) {
        let a = self.target_area.get();
        for (_, area_wrap) in self.stack.borrow().iter() {
            area_wrap.set_margin_start(a.x);
            area_wrap.set_margin_top(a.y);
            area_wrap.set_size_request(a.w, a.h);
        }
    }

    /// Показывает произвольную карточку по центру целевого монитора поверх общего затемнения. Возвращает `close()`.
    pub fn push_card(
        &self,
        card: &impl IsA<Widget>,
        on_escape: Option<Rc<dyn Fn()>>,
    ) -> Rc<dyn Fn()> {
        let a = self.target_area.get();

        let scrim = GtkBox::new(Orientation::Vertical, 0);
        scrim.add_css_class("overlay-scrim");
        scrim.set_hexpand(true);
        scrim.set_vexpand(true);
        scrim.set_halign(Align::Fill);
        scrim.set_valign(Align::Fill);

        let area_wrap = GtkBox::new(Orientation::Vertical, 0);
        area_wrap.set_halign(Align::Start);
        area_wrap.set_valign(Align::Start);
        area_wrap.set_margin_start(a.x);
        area_wrap.set_margin_top(a.y);
        area_wrap.set_size_request(a.w, a.h);

        let center = GtkBox::new(Orientation::Vertical, 0);
        center.set_hexpand(true);
        center.set_vexpand(true);
        center.set_halign(Align::Center);
        center.set_valign(Align::Center);
        center.append(card);
        area_wrap.append(&center);
        scrim.append(&area_wrap);

        if let Some((prev, _)) = self.stack.borrow().last() {
            prev.set_sensitive(false);
        } else {
            self.base_panel.set_sensitive(false);
        }

        self.overlay.add_overlay(&scrim);
        self.overlay.set_measure_overlay(&scrim, false);
        self.stack.borrow_mut().push((scrim.clone(), area_wrap));

        if let Some(esc) = on_escape {
            let key = EventControllerKey::new();
            key.connect_key_pressed(move |_, kv, _, _| {
                if kv == Key::Escape {
                    esc();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            scrim.add_controller(key);
        }

        let overlay = self.overlay.clone();
        let base_panel = self.base_panel.clone();
        let stack = self.stack.clone();
        let closed = Rc::new(Cell::new(false));
        Rc::new(move || {
            if closed.get() {
                return;
            }
            closed.set(true);
            {
                let mut st = stack.borrow_mut();
                if let Some(pos) = st.iter().position(|(w, _)| w == &scrim) {
                    st.remove(pos);
                }
                if let Some((top, _)) = st.last() {
                    top.set_sensitive(true);
                } else {
                    base_panel.set_sensitive(true);
                }
            }
            overlay.remove_overlay(&scrim);
        })
    }

    /// Модальное уведомление (аналог overlay.say).
    pub fn say(&self, title: &str, text: &str, ok_text: &str) {
        let card = GtkBox::new(Orientation::Vertical, 14);
        card.add_css_class("overlay-dialog");
        card.set_size_request(420, -1);

        let t_lbl = Label::new(Some(title));
        t_lbl.add_css_class("dialog-title");
        t_lbl.set_halign(Align::Start);

        let body_lbl = Label::new(Some(text));
        body_lbl.set_halign(Align::Start);
        body_lbl.set_wrap(true);
        body_lbl.set_max_width_chars(52);
        body_lbl.set_xalign(0.0);

        let btn_row = GtkBox::new(Orientation::Horizontal, 10);
        btn_row.set_halign(Align::End);
        let btn_ok = Button::with_label(ok_text);
        btn_ok.add_css_class("primary-btn");
        attach_kb_focus(&btn_ok, &self.kb_mode);
        btn_row.append(&btn_ok);

        card.append(&t_lbl);
        card.append(&body_lbl);
        card.append(&btn_row);

        let close_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_esc = {
            let cs = close_slot.clone();
            Rc::new(move || {
                if let Some(ref c) = *cs.borrow() {
                    c();
                }
            })
        };
        let close = self.push_card(&card, Some(close_esc));
        *close_slot.borrow_mut() = Some(close.clone());

        btn_ok.connect_clicked(move |_| close());
        btn_ok.grab_focus();
    }

    /// Модальное подтверждение: по умолчанию в фокусе ВСЕГДА «Отмена» (Bug 45 / Патч 78).
    pub fn confirm(
        &self,
        title: &str,
        text: &str,
        yes_text: &str,
        cancel_text: &str,
        danger: bool,
        on_done: impl FnOnce(bool) + 'static,
    ) {
        let card = GtkBox::new(Orientation::Vertical, 16);
        card.add_css_class("overlay-dialog");
        card.set_size_request(460, -1);

        let t_lbl = Label::new(Some(title));
        t_lbl.add_css_class("dialog-title");
        t_lbl.set_halign(Align::Start);

        let body_lbl = Label::new(Some(text));
        body_lbl.set_halign(Align::Start);
        body_lbl.set_wrap(true);
        body_lbl.set_max_width_chars(56);
        body_lbl.set_xalign(0.0);

        let btn_row = GtkBox::new(Orientation::Horizontal, 10);
        btn_row.set_halign(Align::End);

        let btn_cancel = Button::with_label(cancel_text);
        attach_kb_focus(&btn_cancel, &self.kb_mode);

        let btn_yes = Button::with_label(yes_text);
        btn_yes.add_css_class(if danger { "danger-btn" } else { "primary-btn" });
        attach_kb_focus(&btn_yes, &self.kb_mode);

        btn_row.append(&btn_cancel);
        btn_row.append(&btn_yes);

        card.append(&t_lbl);
        card.append(&body_lbl);
        card.append(&btn_row);

        let cb = Rc::new(RefCell::new(Some(Box::new(on_done) as Box<dyn FnOnce(bool)>)));
        let close_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

        let finish = {
            let cb = cb.clone();
            let cs = close_slot.clone();
            Rc::new(move |ans: bool| {
                if let Some(ref c) = *cs.borrow() {
                    c();
                }
                if let Some(f) = cb.borrow_mut().take() {
                    f(ans);
                }
            })
        };

        let fin_esc = finish.clone();
        let close = self.push_card(
            &card,
            Some(Rc::new(move || {
                fin_esc(false);
            })),
        );
        *close_slot.borrow_mut() = Some(close);

        let fin_no = finish.clone();
        btn_cancel.connect_clicked(move |_| fin_no(false));
        btn_yes.connect_clicked(move |_| finish(true));

        // По умолчанию активна «Отмена», чтобы Enter/Space не стёрли диск
        btn_cancel.grab_focus();
    }
}
