"""Раскладка клавиатуры и выбор ядра.

Обе страницы — наследники существующих из pages.py, чтобы не трогать
проверенный файл и не плодить лишние шаги мастера:
  RegionPage   = TimezonePage  + раскладка 1, раскладка 2, переключение
  AdvancedPage = ReposPage     + ядро

ОСТОРОЖНО: базовый __init__ вызывает retranslate() ДО того, как появятся
наши виджеты — все переопределения защищены hasattr.
"""
from PySide6.QtWidgets import QComboBox, QFormLayout, QLabel

from config_gen import (
    EXTRA_KB_LAYOUTS,
    KB_TOGGLES,
    KERNEL_SETS,
    pick_console_font,
    resolve_keyboard,
)
from i18n import current_lang, tr
from pages import ReposPage, TimezonePage

PRIMARY_KB_LAYOUTS = [
    ("us", "Английская US (us)", "English US (us)"),
    ("ru", "Русская (ru)", "Russian (ru)"),
] + [item for item in EXTRA_KB_LAYOUTS if item[0] not in ("us", "ru")]

TOGGLE_CHOICES = list(KB_TOGGLES.keys())

KERNEL_CHOICES = ["cachyos-bore", "cachyos-bore+lts", "linux", "linux-lts"]
KERNEL_KEYS = {
    "cachyos-bore": "kern_ouvert",
    "cachyos-bore+lts": "kern_both",
    "linux": "kern_linux",
    "linux-lts": "kern_lts",
}


class RegionPage(TimezonePage):
    def __init__(self, state: dict):
        super().__init__(state)
        is_ru = state.get("lang") == "ru"
        state.setdefault("kb_layout1", "us")
        state.setdefault("kb_layout2", "ru" if is_ru else "")
        state.setdefault("kb_toggle", "grp:alt_shift_toggle")

        form = QFormLayout()
        form.setHorizontalSpacing(16)
        form.setVerticalSpacing(10)

        self.l_kb1 = QLabel()
        self.kb1_combo = QComboBox()
        self.kb1_combo.setFixedWidth(280)
        for code, _, _ in PRIMARY_KB_LAYOUTS:
            self.kb1_combo.addItem(code, code)
        self.kb1_combo.currentIndexChanged.connect(self._store_kb)

        self.l_kb2 = QLabel()
        self.kb2_combo = QComboBox()
        self.kb2_combo.setFixedWidth(280)
        self.kb2_combo.addItem("", "")
        for code, _, _ in PRIMARY_KB_LAYOUTS:
            self.kb2_combo.addItem(code, code)
        self.kb2_combo.currentIndexChanged.connect(self._store_kb)

        self.l_toggle = QLabel()
        self.toggle_combo = QComboBox()
        self.toggle_combo.setFixedWidth(220)
        for key in TOGGLE_CHOICES:
            self.toggle_combo.addItem(key, key)
        self.toggle_combo.currentIndexChanged.connect(self._store_kb)

        self.kb_note = QLabel()
        self.kb_note.setObjectName("muted")
        self.kb_note.setWordWrap(True)

        form.addRow(self.l_kb1, self.kb1_combo)
        form.addRow(self.l_kb2, self.kb2_combo)
        form.addRow(self.l_toggle, self.toggle_combo)
        form.addRow(QLabel(), self.kb_note)
        self.body.addSpacing(10)
        self.body.addLayout(form)

        for combo, key in (
            (self.kb1_combo, state["kb_layout1"]),
            (self.kb2_combo, state["kb_layout2"]),
            (self.toggle_combo, state["kb_toggle"]),
        ):
            idx = combo.findData(key)
            if idx >= 0:
                combo.setCurrentIndex(idx)
        self.retranslate()

    def _store_kb(self) -> None:
        self.state["kb_layout1"] = self.kb1_combo.currentData() or "us"
        self.state["kb_layout2"] = self.kb2_combo.currentData() or ""
        tval = self.toggle_combo.currentData()
        if tval:
            self.state["kb_toggle"] = tval
        self.retranslate()

    def retranslate(self) -> None:
        super().retranslate()
        if not hasattr(self, "kb1_combo"):
            return
        lang = current_lang()
        self.title.setText(tr("region_title"))
        self.l_kb1.setText(tr("kb_layout1"))
        self.l_kb2.setText(tr("kb_layout2"))
        self.l_toggle.setText(tr("kb_toggle"))

        for i, (_, ru_name, en_name) in enumerate(PRIMARY_KB_LAYOUTS):
            self.kb1_combo.setItemText(i, ru_name if lang == "ru" else en_name)
        self.kb2_combo.setItemText(0, tr("kb_none"))
        for i, (_, ru_name, en_name) in enumerate(PRIMARY_KB_LAYOUTS, start=1):
            self.kb2_combo.setItemText(i, ru_name if lang == "ru" else en_name)

        for i, key in enumerate(TOGGLE_CHOICES):
            self.toggle_combo.setItemText(i, KB_TOGGLES[key]["ru" if lang == "ru" else "en"])

        console_km, layouts, opts = resolve_keyboard(self.state)
        multi = len(layouts) >= 2
        self.toggle_combo.setEnabled(multi)

        font = pick_console_font(self.state.get("lang") or "en")
        if multi:
            tlabel = KB_TOGGLES[opts]["ru" if lang == "ru" else "en"]
            desc = f"{', '.join(layouts)} ({tlabel})"
            note = f"{', '.join(layouts)} — {tlabel}"
        else:
            desc = layouts[0]
            note = tr("kb_note_single")
        self.kb_note.setText(f'{note}\n{tr("kb_console")}: {console_km} / {font}')
        self.state["kb_desc"] = desc


class AdvancedPage(ReposPage):
    def __init__(self, state: dict):
        super().__init__(state)
        state.setdefault("kernel", "cachyos-bore")

        form = QFormLayout()
        form.setHorizontalSpacing(16)
        form.setVerticalSpacing(12)

        self.l_kern = QLabel()
        self.kern_combo = QComboBox()
        self.kern_combo.setFixedWidth(320)
        for key in KERNEL_CHOICES:
            self.kern_combo.addItem(key, key)
        self.kern_combo.currentIndexChanged.connect(self._store_kern)

        self.kern_note = QLabel()
        self.kern_note.setObjectName("muted")
        self.kern_note.setWordWrap(True)

        form.addRow(self.l_kern, self.kern_combo)
        form.addRow(QLabel(), self.kern_note)
        self.body.addSpacing(16)
        self.body.addLayout(form)

        idx = self.kern_combo.findData(state["kernel"])
        if idx >= 0:
            self.kern_combo.setCurrentIndex(idx)
        self.retranslate()

    def _store_kern(self) -> None:
        data = self.kern_combo.currentData()
        if data:
            self.state["kernel"] = data
        self.retranslate()

    def retranslate(self) -> None:
        super().retranslate()
        if not hasattr(self, "kern_combo"):
            return
        self.title.setText(tr("adv_title"))
        self.l_kern.setText(tr("kern_label"))
        for i, key in enumerate(KERNEL_CHOICES):
            self.kern_combo.setItemText(i, tr(KERNEL_KEYS[key]))
        pkgs = " + ".join(KERNEL_SETS.get(self.state.get("kernel") or "cachyos-bore", ["linux-cachyos-bore"]))
        self.kern_note.setText(f'{tr("kern_note")}\n{tr("kern_pkgs")}: {pkgs}')
        self.state["kernel_desc"] = pkgs
