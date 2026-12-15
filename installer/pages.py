"""Страницы установщика."""
import json
import os
import re
import shutil
import subprocess
from pathlib import Path

from PySide6.QtCore import QElapsedTimer, QProcess, QProcessEnvironment, Qt, QTimer, Signal
from PySide6.QtGui import QFont, QTextCursor
from PySide6.QtWidgets import (
    QButtonGroup, QCheckBox, QComboBox, QFormLayout, QGroupBox, QHBoxLayout,
    QLabel, QLineEdit, QPlainTextEdit, QProgressBar, QPushButton, QRadioButton,
    QScrollArea, QVBoxLayout, QWidget,
)

from desktops import DESKTOP_ENVIRONMENTS, WINDOW_MANAGERS
from i18n import current_lang, set_lang, tr
from theme import C

# Bug 68: pacman внутри archinstall сидит в псевдотерминале и рисует
# прогресс-бары кодами курсора (ESC[5E, ESC[6F, ESC[K, ESC[?25l) и \r.
# Раньше резались только цвета ESC[...m, остальное летело в окно сырым.
# Теперь — любые CSI/OSC/двухсимвольные ESC-последовательности.
_ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]")
# Конец строки для окна лога. \r — перерисовка строки бара, ESC[nA/B/E/F —
# переход курсора на другую строку: тоже граница, иначе кадры склеятся с текстом.
_RE_EOL = re.compile(r"\r\n|\r|\n|\x1b\[\d*[ABEF]")
# Хвост прогресс-бара pacman: «[####----] 42%» (ILoveCandy рисует C, c и o).
_RE_BAR = re.compile(r"\s*\[[#\-Cco ]*\]\s*(\d{1,3})%\s*$")


# Bug 34(г): финальные/аварийные подсказки самого archinstall ведут на чужой
# GitHub, /var/log/archinstall и интерактивный `archinstall share-log`.
_ARCHINSTALL_TAIL_HINTS = (
    "github.com/archlinux/archinstall",
    "Archinstall experienced the above error",
    "Hint: To upload the log and get a shareable URL",
    "archinstall share-log",
    "/var/log/archinstall",
)


def _clean_line(raw: str) -> str | None:
    """Строка для окна лога или None, если показывать нечего.

    Промежуточные кадры прогресс-бара, строки загрузки (со скоростью) и
    чужие подсказки archinstall выкидываем; у финального кадра
    «(n/m) installing foo [###] 100%» срезаем сам бар и оставляем текст.
    """
    line = _ANSI.sub("", raw).rstrip()
    if not line.strip():
        return None
    if any(hint in line for hint in _ARCHINSTALL_TAIL_HINTS):
        return None
    m = _RE_BAR.search(line)
    if m:
        if m.group(1) != "100" or "B/s" in line or line.lstrip().startswith("Total"):
            return None
        line = line[:m.start()].rstrip()
    return line or None


# --- v9: разбор потока archinstall для индикатора этапа ---
# Префикс логгера "[2026-07-27 12:00:50] - INFO - ". В stdout обычно не
# приходит (в GUI строки видны голыми), но если придёт — срежем.
_RE_LOGPFX = re.compile(r"^\[[^\]]+\]\s*-\s*\w+\s*-\s*")
# pacman: "(347/932) installing foo". Строго действия с пакетами в начале
# строки, чтобы не считать за пакеты «Total (n/m) 450 MiB», проверки ключей
# и alpm-хуки «(1/14) Reloading system manager configuration...».
_RE_PKGNUM = re.compile(
    r"^\((\d+)/(\d+)\)\s+(?:installing|upgrading|reinstalling)\b"
)
# Эти две ТОЧНО есть, сняты с живого лога t23.
_RE_PKGS = re.compile(r"Installing packages:\s*\[(.+?)\]")
_RE_PROFILE = re.compile(r"Installing profile\s+(.+?)\s*\.{0,3}$")
# Общие фазы: подстрока -> ключ i18n.
_STAGE_HINTS = (
    ("fetching", "stage_db"),
    ("device modifications", "stage_disk"),
    ("post-transaction hooks", "stage_hooks"),
    ("executing custom command", "stage_config"),
    ("fstab", "stage_fstab"),
    ("syncing", "stage_sync"),
)


def _filter_display_lines(
    raws: list[str],
    in_custom_cmd: bool = False,
    last: str | None = None,
) -> tuple[list[str], bool, str | None]:
    """Отбирает строки для окна лога, скрывая эхо custom_commands и дубли."""
    out: list[str] = []
    for raw in raws:
        stripped = _ANSI.sub("", raw).rstrip()
        if in_custom_cmd:
            if stripped.endswith('" ...'):
                in_custom_cmd = False
            continue
        plain = _RE_LOGPFX.sub("", stripped.lstrip())
        if plain.startswith('Executing custom command "'):
            if not stripped.endswith('" ...'):
                in_custom_cmd = True
            continue
        line = _clean_line(stripped)
        if line is None or line == last:
            continue
        last = line
        out.append(line + "\n")
    return out, in_custom_cmd, last


INSTALL_LOG_TMP = Path("/tmp/ouvert/install.log")
TARGET_INSTALL_LOG_REL = Path("var/log/ouvert-install.log")


def _persist_install_log(
    src: Path = INSTALL_LOG_TMP,
    target_root: Path = Path("/mnt"),
    require_mount: bool = True,
) -> Path | None:
    """Bug 34(г): копирует лог из tmpfs в установленную ОС (/var/log/ouvert-install.log)."""
    try:
        if not src.is_file():
            return None
        if require_mount and not os.path.ismount(target_root):
            return None
        dst = target_root / TARGET_INSTALL_LOG_REL
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
        os.chmod(dst, 0o600)
        return dst
    except OSError:
        return None

# --- v10: брендинг вывода archinstall ---
# Меняем ТОЛЬКО фразу «Arch Linux» (с пробелом, по границам слова).
# НЕ трогаем archlinux-keyring-wkd-sync (юнит), /var/log/archinstall (путь),
# arch-chroot (команда) — в них пробела нет. Три строки, которые это чинит,
# сняты с живого лога t24: Fetching / keyring sync / NTP servers.
_BRAND_SRC = "Arch Linux"
_BRAND_DST = "Ouvert Linux"
_RE_BRAND = re.compile(r"\bArch Linux\b")


def _rebrand(text: str, carry: str = "") -> tuple[str, str]:
    """Подменяет бренд ТОЛЬКО для показа в окне (в файл лога идёт сырой текст).

    Поток приходит кусками, фраза может разорваться на границе чтения.
    Возвращает (готовый к показу текст, отложенный хвост).
    """
    text = carry + text
    keep = 0
    for n in range(min(len(_BRAND_SRC) - 1, len(text)), 0, -1):
        if _BRAND_SRC.startswith(text[-n:]):
            keep = n
            break
    if keep:
        return _RE_BRAND.sub(_BRAND_DST, text[:-keep]), text[-keep:]
    return _RE_BRAND.sub(_BRAND_DST, text), ""

GFX_DRIVERS = [
    "All open-source",
    "AMD / ATI (open-source)",
    "Intel (open-source)",
    "Nvidia (open kernel module for newer GPUs, Turing+)",
    "Nvidia (open-source nouveau driver)",
    "VirtualBox (open-source)",
]


class BasePage(QWidget):
    def __init__(self, state: dict):
        super().__init__()
        self.state = state
        self.title = QLabel()
        self.title.setObjectName("pageTitle")

        self.body = QVBoxLayout()
        root = QVBoxLayout(self)
        root.setContentsMargins(36, 28, 36, 20)
        root.addWidget(self.title)
        root.addSpacing(10)
        root.addLayout(self.body)
        root.addStretch()

    def retranslate(self) -> None:
        pass

    def on_enter(self) -> None:
        pass


class WelcomePage(BasePage):
    lang_changed = Signal()

    def __init__(self, state: dict):
        super().__init__(state)
        self.text = QLabel()
        self.text.setWordWrap(True)

        self.lang_combo = QComboBox()
        self.lang_combo.addItem("Русский", "ru")
        self.lang_combo.addItem("English", "en")
        self.lang_combo.setFixedWidth(240)
        self.lang_combo.currentIndexChanged.connect(self._on_lang)

        self.body.addWidget(self.text)
        self.body.addSpacing(12)
        self.body.addWidget(self.lang_combo)
        self.retranslate()

    def _on_lang(self) -> None:
        lang = self.lang_combo.currentData()
        self.state["lang"] = lang
        set_lang(lang)
        self.lang_changed.emit()

    def retranslate(self) -> None:
        self.title.setText(tr("welcome_title"))
        self.text.setText(tr("welcome_text"))


class NetworkPage(BasePage):
    """Проводное — просто проверка. Wi-Fi — скан и подключение через iwd."""

    _NET_PROBES = (
        "https://archlinux.org",
        "https://archlinux.org",
        "https://geo.mirror.pkgbuild.com",
        "https://github.com",
    )
    _NET_RETRY_MS = 400

    def __init__(self, state: dict):
        super().__init__(state)
        self.state.setdefault("net_ok", False)
        self._busy = False
        self._probes: list[str] = []

        self.type_label = QLabel()
        self.rb_wired = QRadioButton()
        self.rb_wifi = QRadioButton()
        grp = QButtonGroup(self)
        grp.addButton(self.rb_wired)
        grp.addButton(self.rb_wifi)
        self.rb_wired.toggled.connect(self._type_changed)

        self.status = QLabel()
        self.status.setWordWrap(True)
        self.check_btn = QPushButton()
        self.check_btn.clicked.connect(self.run_check)

        # --- блок Wi-Fi ---
        self.wifi_box = QWidget()
        wf = QFormLayout(self.wifi_box)
        wf.setHorizontalSpacing(16)
        wf.setVerticalSpacing(10)
        self.l_iface, self.l_ssid, self.l_pass = QLabel(), QLabel(), QLabel()
        self.dev_combo = QComboBox()
        self.dev_combo.setFixedWidth(220)
        row = QHBoxLayout()
        self.net_combo = QComboBox()
        self.net_combo.setMinimumWidth(220)
        self.scan_btn = QPushButton()
        self.scan_btn.clicked.connect(self.scan)
        row.addWidget(self.net_combo, 1)
        row.addWidget(self.scan_btn)
        self.pass_edit = QLineEdit()
        self.pass_edit.setEchoMode(QLineEdit.EchoMode.Password)
        self.pass_edit.setFixedWidth(220)
        self.connect_btn = QPushButton()
        self.connect_btn.clicked.connect(self.wifi_connect)
        wf.addRow(self.l_iface, self.dev_combo)
        wf.addRow(self.l_ssid, row)
        wf.addRow(self.l_pass, self.pass_edit)
        wf.addRow(QLabel(), self.connect_btn)
        self.wifi_box.hide()

        if shutil.which("iwctl") is None:
            self.rb_wifi.setEnabled(False)

        top = QHBoxLayout()
        top.addWidget(self.rb_wired)
        top.addSpacing(20)
        top.addWidget(self.rb_wifi)
        top.addStretch()
        top.addWidget(self.check_btn)

        self.body.addWidget(self.type_label)
        self.body.addLayout(top)
        self.body.addWidget(self.wifi_box)
        self.body.addSpacing(8)
        self.body.addWidget(self.status)
        self.retranslate()

    # --- логика ---
    def on_enter(self) -> None:
        if not self.rb_wired.isChecked() and not self.rb_wifi.isChecked():
            self.rb_wired.setChecked(True)  # вызовет проверку
        elif not self.state.get("net_ok"):
            self.run_check()

    def _type_changed(self) -> None:
        wired = self.rb_wired.isChecked()
        self.wifi_box.setVisible(not wired)
        if wired:
            self.run_check()
        else:
            self._fill_devices()

    def _set_status(self, text: str, ok: bool | None = None) -> None:
        color = {True: C["blue"], False: C["coral"], None: C["muted"]}[ok]
        self.status.setText(text)
        self.status.setStyleSheet(f"color: {color}; font-weight: 600;")

    def run_check(self) -> None:
        if self._busy:
            return
        self._busy = True
        self._probes = list(self._NET_PROBES)
        self._set_status(tr("net_checking"))
        self._start_probe()

    def _start_probe(self) -> None:
        if not self._probes:
            self._finish_check(False)
            return
        url = self._probes.pop(0)
        self._chk = QProcess(self)
        self._chk.finished.connect(self._check_done)
        self._chk.errorOccurred.connect(self._probe_error)
        self._chk.start(
            "curl",
            ["-sI", "--connect-timeout", "3", "--max-time", "4", url],
        )

    def _probe_error(self, error: QProcess.ProcessError) -> None:
        if error == QProcess.ProcessError.FailedToStart:
            self._check_done(1, QProcess.ExitStatus.NormalExit)

    def _check_done(self, code: int, _s) -> None:
        if not self._busy:
            return
        if code == 0:
            self._finish_check(True)
            return
        if self._probes:
            QTimer.singleShot(self._NET_RETRY_MS, self._start_probe)
            return
        self._finish_check(False)

    def _finish_check(self, ok: bool) -> None:
        self._busy = False
        self._probes.clear()
        self.state["net_ok"] = ok
        self._set_status(tr("net_ok_msg") if ok else tr("net_fail"), ok)

    def _fill_devices(self) -> None:
        self.dev_combo.clear()
        try:
            out = subprocess.run(
                ["iwctl", "device", "list"], capture_output=True, text=True, timeout=10
            ).stdout
        except Exception:
            out = ""
        for line in _ANSI.sub("", out).splitlines():
            parts = line.split()
            if len(parts) >= 3 and "station" in line:
                self.dev_combo.addItem(parts[0])
        if self.dev_combo.count() == 0:
            self._set_status(tr("net_no_iface"), False)

    def scan(self) -> None:
        dev = self.dev_combo.currentText()
        if not dev:
            self._set_status(tr("net_no_iface"), False)
            return
        subprocess.run(["iwctl", "station", dev, "scan"], capture_output=True)
        self._set_status(tr("net_checking"))
        QTimer.singleShot(2500, self._get_networks)

    def _get_networks(self) -> None:
        dev = self.dev_combo.currentText()
        try:
            out = subprocess.run(
                ["iwctl", "station", dev, "get-networks"],
                capture_output=True, text=True, timeout=10,
            ).stdout
        except Exception:
            out = ""
        self.net_combo.clear()
        seen = set()
        for line in _ANSI.sub("", out).splitlines():
            line = line.strip().lstrip(">").strip()
            if not line or line.startswith(("Available networks", "Network name", "---")):
                continue
            ssid = re.split(r"\s{2,}", line)[0].strip()
            if ssid and ssid not in seen:
                seen.add(ssid)
                self.net_combo.addItem(ssid)
        self._set_status("", None)

    def wifi_connect(self) -> None:
        dev = self.dev_combo.currentText()
        ssid = self.net_combo.currentText()
        if not dev or not ssid:
            return
        self._set_status(tr("net_connecting"))
        args = ["station", dev, "connect", ssid]
        pw = self.pass_edit.text()
        if pw:
            args = ["--passphrase", pw] + args
        self._con = QProcess(self)
        self._con.finished.connect(lambda *_: QTimer.singleShot(2000, self.run_check))
        self._con.start("iwctl", args)

    def retranslate(self) -> None:
        self.title.setText(tr("network_title"))
        self.type_label.setText(tr("net_type"))
        self.rb_wired.setText(tr("net_wired"))
        self.rb_wifi.setText(tr("net_wifi") if self.rb_wifi.isEnabled() else tr("net_wifi") + " — " + tr("net_host_only"))
        self.check_btn.setText(tr("net_check"))
        self.l_iface.setText(tr("net_iface"))
        self.l_ssid.setText(tr("net_ssid"))
        self.l_pass.setText(tr("net_pass"))
        self.scan_btn.setText(tr("net_scan"))
        self.connect_btn.setText(tr("net_connect"))


class TimezonePage(BasePage):
    _FALLBACK = ["Europe/Moscow", "Europe/London", "UTC"]

    def __init__(self, state: dict):
        super().__init__(state)
        try:
            from zoneinfo import available_timezones
            tzs = sorted(
                t for t in available_timezones()
                if "/" in t and not t.startswith(("Etc/", "SystemV/", "US/", "posix", "right"))
            )
        except Exception:
            tzs = [t for t in self._FALLBACK if "/" in t]

        self.regions: dict[str, list[str]] = {}
        for t in tzs:
            region, _, city = t.partition("/")
            self.regions.setdefault(region, []).append(city)

        form = QFormLayout()
        form.setHorizontalSpacing(16)
        form.setVerticalSpacing(12)
        self.l_region, self.l_city = QLabel(), QLabel()
        self.region_combo = QComboBox()
        self.city_combo = QComboBox()
        for w in (self.region_combo, self.city_combo):
            w.setFixedWidth(280)
        self.region_combo.addItems(sorted(self.regions))
        self.region_combo.currentTextChanged.connect(self._fill_cities)
        self.city_combo.currentTextChanged.connect(self._store)
        form.addRow(self.l_region, self.region_combo)
        form.addRow(self.l_city, self.city_combo)
        self.body.addLayout(form)

        # ничего не выбрано заранее: пояс выбирают осознанно
        self.region_combo.setCurrentIndex(-1)
        self.city_combo.setEnabled(False)
        tz = self.state.get("timezone") or ""
        region, _, city = tz.partition("/")
        if region in self.regions:
            self.region_combo.setCurrentText(region)
            if city in self.regions[region]:
                self.city_combo.setCurrentText(city)
        self.retranslate()

    def _fill_cities(self, region: str) -> None:
        self.city_combo.clear()
        self.city_combo.addItems(self.regions.get(region, []))
        self.city_combo.setCurrentIndex(-1)
        self.city_combo.setEnabled(bool(region))
        self.state.pop("timezone", None)

    def _store(self, city: str) -> None:
        if city:
            self.state["timezone"] = f"{self.region_combo.currentText()}/{city}"

    def validate(self) -> str | None:
        if not self.state.get("timezone"):
            return tr("err_no_tz")
        return None

    def retranslate(self) -> None:
        self.title.setText(tr("tz_title"))
        self.l_region.setText(tr("tz_region"))
        self.l_city.setText(tr("tz_city"))
        self.region_combo.setPlaceholderText(tr("tz_pick_region"))
        self.city_combo.setPlaceholderText(tr("tz_pick_city"))


class DiskPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.warn = QLabel()
        self.warn.setObjectName("warning")
        self.refresh_btn = QPushButton()
        self.refresh_btn.clicked.connect(self.refresh)
        self.empty = QLabel()
        self.empty.setObjectName("muted")

        self.group = QButtonGroup(self)
        self.list_box = QVBoxLayout()
        holder = QWidget()
        holder.setLayout(self.list_box)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setWidget(holder)

        top = QHBoxLayout()
        top.addWidget(self.warn)
        top.addStretch()
        top.addWidget(self.refresh_btn)

        self.body.addLayout(top)
        self.body.addWidget(self.empty)
        self.body.addWidget(scroll)
        self.retranslate()

    def on_enter(self) -> None:
        self.refresh()

    @staticmethod
    def _list_disks() -> list[dict]:
        try:
            out = subprocess.run(
                ["lsblk", "-J", "-d", "-b", "-o", "NAME,SIZE,MODEL,TYPE,PATH,RM"],
                capture_output=True, text=True, timeout=10,
            ).stdout
            devices = json.loads(out).get("blockdevices", [])
        except Exception:
            return []
        return [
            d for d in devices
            if d.get("type") == "disk"
            and not str(d.get("name", "")).startswith(("zram", "fd"))
            and int(d.get("size") or 0) > 0
        ]

    def refresh(self) -> None:
        for b in self.group.buttons():
            self.group.removeButton(b)
        while self.list_box.count():
            item = self.list_box.takeAt(0)
            if item.widget():
                item.widget().deleteLater()

        disks = self._list_disks()
        self.empty.setVisible(not disks)
        selected = self.state.get("disk")
        for d in disks:
            size_gib = int(d.get("size") or 0) / 2**30
            model = (d.get("model") or "").strip()
            rm = "  [USB]" if d.get("rm") else ""
            text = f'{d["path"]}  —  {size_gib:.1f} GiB  {model}{rm}'
            rb = QRadioButton(text)
            rb.toggled.connect(
                lambda on, p=d["path"], t=text, sz=int(d.get("size") or 0): on
                and self.state.update(disk=p, disk_desc=t, disk_size=sz)
            )
            self.group.addButton(rb)
            self.list_box.addWidget(rb)
            if d["path"] == selected:
                rb.setChecked(True)
        self.list_box.addStretch()

    def retranslate(self) -> None:
        self.title.setText(tr("disk_title"))
        self.warn.setText("⚠ " + tr("disk_warn"))
        self.refresh_btn.setText(tr("refresh"))
        self.empty.setText(tr("no_disks"))


class UserPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        form = QFormLayout()
        form.setHorizontalSpacing(16)
        form.setVerticalSpacing(12)

        self.username = QLineEdit()
        self.password = QLineEdit()
        self.password.setEchoMode(QLineEdit.EchoMode.Password)
        self.password2 = QLineEdit()
        self.password2.setEchoMode(QLineEdit.EchoMode.Password)
        self.root_password = QLineEdit()
        self.root_password.setEchoMode(QLineEdit.EchoMode.Password)
        self.root_password2 = QLineEdit()
        self.root_password2.setEchoMode(QLineEdit.EchoMode.Password)
        self.hostname = QLineEdit(self.state.get("hostname", "ouvert"))

        for w in (self.username, self.password, self.password2,
                  self.root_password, self.root_password2, self.hostname):
            w.setFixedWidth(320)

        self.l_user, self.l_pass, self.l_pass2, self.l_host = (QLabel() for _ in range(4))
        self.l_root_pass = QLabel()
        self.l_root_pass2 = QLabel()
        self.root_note = QLabel()
        self.root_note.setObjectName("muted")
        self.root_note.setWordWrap(True)
        form.addRow(self.l_user, self.username)
        form.addRow(self.l_pass, self.password)
        form.addRow(self.l_pass2, self.password2)
        form.addRow(self.l_root_pass, self.root_password)
        form.addRow(self.l_root_pass2, self.root_password2)
        form.addRow(QLabel(), self.root_note)
        form.addRow(self.l_host, self.hostname)

        self.username.textChanged.connect(lambda t: self.state.update(username=t.strip()))
        self.password.textChanged.connect(lambda t: self.state.update(password=t))
        self.password2.textChanged.connect(lambda t: self.state.update(password2=t))
        self.root_password.textChanged.connect(lambda t: self.state.update(root_password=t))
        self.root_password2.textChanged.connect(lambda t: self.state.update(root_password2=t))
        self.hostname.textChanged.connect(lambda t: self.state.update(hostname=t.strip()))

        self.body.addLayout(form)
        self.retranslate()

    def retranslate(self) -> None:
        self.title.setText(tr("user_title"))
        self.l_user.setText(tr("username"))
        self.l_pass.setText(tr("password"))
        self.l_pass2.setText(tr("password2"))
        self.l_root_pass.setText(tr("root_password"))
        self.l_root_pass2.setText(tr("root_password2"))
        self.root_note.setText(tr("root_password_note"))
        self.l_host.setText(tr("hostname"))


class DesktopPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.group = QButtonGroup(self)
        self.group.setExclusive(True)

        self.de_box = QGroupBox()
        self.wm_box = QGroupBox()
        self._fill(self.de_box, DESKTOP_ENVIRONMENTS)
        self._fill(self.wm_box, WINDOW_MANAGERS)

        row = QHBoxLayout()
        row.setSpacing(16)
        row.addWidget(self.de_box, 1)
        row.addWidget(self.wm_box, 1)

        container = QWidget()
        container.setLayout(row)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setWidget(container)
        self.body.addWidget(scroll)
        self.retranslate()

    def _fill(self, box: QGroupBox, items: list[tuple[str, str, str]]) -> None:
        lay = QVBoxLayout(box)
        for display, profile, greeter in items:
            rb = QRadioButton(display)
            rb.toggled.connect(
                lambda on, d=display, p=profile, g=greeter: on and self.state.update(
                    profile=p, profile_name=d, greeter=g
                )
            )
            if profile == self.state.get("profile"):
                rb.setChecked(True)
            self.group.addButton(rb)
            lay.addWidget(rb)
        lay.addStretch()

    def retranslate(self) -> None:
        self.title.setText(tr("desktop_title"))
        self.de_box.setTitle(tr("de_group"))
        self.wm_box.setTitle(tr("wm_group"))


class GfxPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.hint = QLabel()
        self.hint.setObjectName("muted")
        self.hint.setWordWrap(True)
        self.body.addWidget(self.hint)
        self.body.addSpacing(8)

        self.group = QButtonGroup(self)
        # Патч 71: в state и archinstall — английское значение, на экране — перевод
        self.rbs = []
        for drv in GFX_DRIVERS:
            rb = QRadioButton()
            rb.toggled.connect(lambda on, d=drv: on and self.state.update(gfx=d))
            if drv == self.state.get("gfx"):
                rb.setChecked(True)
            self.group.addButton(rb)
            self.body.addWidget(rb)
            self.rbs.append((rb, drv))
        self.retranslate()

    def retranslate(self) -> None:
        self.title.setText(tr("gfx_title"))
        self.hint.setText(tr("gfx_hint"))
        for rb, drv in self.rbs:
            rb.setText(tr(drv))



class SoftwarePage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        from config_gen import BROWSERS, EDITORS

        self.lbl_browser = QLabel()
        self.lbl_browser.setStyleSheet("font-weight: 600;")
        self.body.addWidget(self.lbl_browser)
        self.grp_browser = QButtonGroup(self)
        self.none_rbs = []
        cur_b = self.state.get("browser", "waterfox-bin")
        for pkg, name in BROWSERS:
            rb = QRadioButton(tr(name) if pkg == "" else name)
            rb.toggled.connect(lambda on, p=pkg: on and self.state.update(browser=p))
            if pkg == cur_b:
                rb.setChecked(True)
            self.grp_browser.addButton(rb)
            self.body.addWidget(rb)
            if pkg == "":
                self.none_rbs.append(rb)

        self.body.addSpacing(10)
        self.lbl_editor = QLabel()
        self.lbl_editor.setStyleSheet("font-weight: 600;")
        self.body.addWidget(self.lbl_editor)
        self.grp_editor = QButtonGroup(self)
        cur_e = self.state.get("editor", "kate")
        for pkg, name in EDITORS:
            rb = QRadioButton(tr(name) if pkg == "" else name)
            rb.toggled.connect(lambda on, p=pkg: on and self.state.update(editor=p))
            if pkg == cur_e:
                rb.setChecked(True)
            self.grp_editor.addButton(rb)
            self.body.addWidget(rb)
            if pkg == "":
                self.none_rbs.append(rb)

        self.body.addSpacing(10)
        self.lbl_gaming = QLabel()
        self.lbl_gaming.setStyleSheet("font-weight: 600;")
        self.body.addWidget(self.lbl_gaming)
        self.cb_protonup = QCheckBox()
        self.cb_protonup.setChecked(bool(self.state.get("protonup", True)))
        self.cb_protonup.toggled.connect(lambda on: self.state.update(protonup=on))
        self.body.addWidget(self.cb_protonup)

        self.hint_protonup = QLabel()
        self.hint_protonup.setObjectName("muted")
        self.hint_protonup.setWordWrap(True)
        self.body.addWidget(self.hint_protonup)
        self.retranslate()

    def retranslate(self) -> None:
        self.title.setText(tr("sw_title"))
        self.lbl_browser.setText(tr("sw_browser"))
        self.lbl_editor.setText(tr("sw_editor"))
        self.lbl_gaming.setText(tr("sw_gaming"))
        self.cb_protonup.setText(tr("sw_protonup"))
        self.hint_protonup.setText(tr("sw_protonup_hint"))
        for rb in self.none_rbs:
            rb.setText(tr("sw_none"))


class ReposPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.note = QLabel()
        self.note.setObjectName("muted")
        self.note.setWordWrap(True)
        self.warn = QLabel()
        self.warn.setObjectName("muted")
        self.warn.setWordWrap(True)

        self.cb_multilib = QCheckBox("multilib")
        self.cb_testing = QCheckBox("testing (core-testing + extra-testing)")
        self.cb_mtesting = QCheckBox("multilib-testing")
        self.cb_multilib.setChecked("multilib" in self.state.get("repos", []))
        for cb in (self.cb_multilib, self.cb_testing, self.cb_mtesting):
            cb.toggled.connect(self._store)

        self.body.addWidget(self.cb_multilib)
        self.body.addWidget(self.note)
        self.body.addSpacing(10)
        self.body.addWidget(self.cb_testing)
        self.body.addWidget(self.cb_mtesting)
        self.body.addWidget(self.warn)
        self.retranslate()

    def _store(self) -> None:
        repos = []
        if self.cb_multilib.isChecked():
            repos.append("multilib")
        if self.cb_testing.isChecked():
            repos.append("testing")
        if self.cb_mtesting.isChecked():
            repos.append("multilib-testing")
        self.state["repos"] = repos

    def retranslate(self) -> None:
        self.title.setText(tr("repo_title"))
        self.note.setText(tr("repo_multilib_note"))
        self.warn.setText("⚠ " + tr("repo_testing_warn"))


class SummaryPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.text = QLabel()
        self.text.setTextFormat(Qt.TextFormat.RichText)
        self.body.addWidget(self.text)
        self.retranslate()

    def on_enter(self) -> None:
        s = self.state
        ns = tr("not_set")
        rows = [
            (tr("lang_label"), "Русский" if s.get("lang") == "ru" else "English"),
            (tr("username"), s.get("username") or ns),
            (tr("root_password_status"),
             tr("root_password_set") if s.get("root_password")
             else tr("root_password_locked")),
            (tr("hostname"), s.get("hostname") or ns),
            (tr("tz_label"), s.get("timezone") or ns),
            (tr("desktop_label"), s.get("profile_name") or ns),
            (tr("gfx_label"), tr(s["gfx"]) if s.get("gfx") else ns),  # Патч 71
            (tr("sw_label"), ", ".join(filter(None, [
                s.get("browser", "waterfox-bin"),
                s.get("editor", "kate"),
                "protonup-qt" if s.get("protonup", True) else "",
            ])) or "—"),
            (tr("repos_label"), ", ".join(s.get("repos") or []) or "—"),
            (tr("disk_label"), s.get("disk_desc") or ns),
            (tr("part_label"), s.get("part_desc") or ns),
            (tr("kb_label"), s.get("kb_desc") or ns),
            (tr("kern_label"), s.get("kernel_desc") or ns),
        ]
        html = "".join(
            f"<p style='margin:6px 0'><span style='color:{C['muted']}'>{k}:</span> {v}</p>"
            for k, v in rows
        )
        self.text.setText(html)

    def retranslate(self) -> None:
        self.title.setText(tr("summary_title"))
        self.on_enter()


class ProgressPage(BasePage):
    def __init__(self, state: dict):
        super().__init__(state)
        self.elapsed_label = QLabel("00:00:00")
        self.elapsed_label.setObjectName("muted")
        self.elapsed_label.setFont(QFont("Monospace"))
        self.elapsed_label.hide()
        title_row = QHBoxLayout()
        self.layout().removeWidget(self.title)
        title_row.addWidget(self.title)
        title_row.addStretch()
        title_row.addWidget(self.elapsed_label)
        self.layout().insertLayout(0, title_row)
        self._elapsed = QElapsedTimer()
        self._elapsed_timer = QTimer(self)
        self._elapsed_timer.setInterval(250)
        self._elapsed_timer.timeout.connect(self._update_elapsed)

        self.status = QLabel()
        self.log = QPlainTextEdit()
        self.log.setReadOnly(True)
        mono = QFont("Monospace")
        mono.setStyleHint(QFont.StyleHint.TypeWriter)
        self.log.setFont(mono)
        self.reboot_btn = QPushButton()
        self.reboot_btn.setObjectName("primary")
        self.reboot_btn.hide()
        self.reboot_btn.clicked.connect(
            lambda: QProcess.startDetached("systemctl", ["reboot"])
        )

        # --- v9: маркиз + строка этапа ---
        self.bar = QProgressBar()
        self.bar.setTextVisible(False)
        self.bar.setRange(0, 0)          # 0,0 = бесконечная бегущая полоса
        self.bar.setFixedHeight(10)
        self.bar.setStyleSheet(
            f"QProgressBar {{ background: {C['line']}; border: none; border-radius: 5px; }}"
            f"QProgressBar::chunk {{ background: {C['blue']}; border-radius: 5px; }}"
        )
        self.stage = QLabel()
        self.stage.setObjectName("muted")
        self.bar.hide()
        self.stage.hide()

        self.body.addWidget(self.status)
        self.body.addWidget(self.bar)
        self.body.addWidget(self.stage)
        self.body.addWidget(self.log, 1)
        self.body.addWidget(self.reboot_btn, alignment=Qt.AlignmentFlag.AlignRight)

        self.proc: QProcess | None = None
        self._logfile = None
        self._buf = ""          # хвост неполной строки между чтениями
        self._wbuf = ""         # v10: хвост на случай разрыва «Arch Linux»
        self._dbuf = ""         # Bug 68: хвост неполной строки для окна лога
        self._last = None       # Bug 68: последняя показанная строка (без дублей кадров)
        self._in_custom_cmd = False   # скрытие многострочного эха custom_commands
        self._scan_in_cmd = False
        self.retranslate()

    def start_elapsed_time(self) -> None:
        self._elapsed.start()
        self._update_elapsed()
        self.elapsed_label.show()
        self._elapsed_timer.start()

    def _update_elapsed(self) -> None:
        seconds = self._elapsed.elapsed() // 1000
        hours, remainder = divmod(seconds, 3600)
        minutes, seconds = divmod(remainder, 60)
        self.elapsed_label.setText(f"{hours:02d}:{minutes:02d}:{seconds:02d}")

    def start_install(self, config_path: Path, creds_path: Path) -> None:
        self.status.setText(tr("progress_running"))
        self._buf = ""
        self._wbuf = ""
        self._dbuf = ""
        self._last = None
        self._in_custom_cmd = False
        self._scan_in_cmd = False
        self.bar.show()
        self.stage.setText(tr("stage_prepare"))
        self.stage.show()
        INSTALL_LOG_TMP.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.chmod(INSTALL_LOG_TMP.parent, 0o700)
        except OSError:
            pass
        self._logfile = open(INSTALL_LOG_TMP, "a", encoding="utf-8")
        try:
            os.chmod(INSTALL_LOG_TMP, 0o600)
        except OSError:
            pass

        self.proc = QProcess(self)
        env = QProcessEnvironment.systemEnvironment()
        env.insert("TERM", "dumb")
        self.proc.setProcessEnvironment(env)
        self.proc.setProcessChannelMode(QProcess.ProcessChannelMode.MergedChannels)
        self.proc.readyReadStandardOutput.connect(self._append)
        self.proc.finished.connect(self._done)
        self.proc.errorOccurred.connect(self._process_error)
        self.proc.start(
            "archinstall",
            ["--config", str(config_path), "--creds", str(creds_path), "--silent"],
        )

    def _append(self) -> None:
        text = bytes(self.proc.readAllStandardOutput()).decode("utf-8", errors="replace")
        if self._logfile:
            self._logfile.write(text)
            self._logfile.flush()
        self._dbuf += text
        *lines, self._dbuf = _RE_EOL.split(self._dbuf)
        self._show(lines)
        self._scan(text)

    def _show(self, raws: list[str]) -> None:
        """Bug 68 / 34(г): в окно — только целые чистые строки без эха custom_commands."""
        out, self._in_custom_cmd, self._last = _filter_display_lines(
            raws, self._in_custom_cmd, self._last
        )
        if not out:
            return
        shown, self._wbuf = _rebrand("".join(out), self._wbuf)
        self.log.moveCursor(QTextCursor.MoveOperation.End)
        self.log.insertPlainText(shown)
        sb = self.log.verticalScrollBar()
        sb.setValue(sb.maximum())

    def _scan(self, chunk: str) -> None:
        """Вытаскивает из потока archinstall текущий этап. Никогда не кидает
        исключений наружу: сломанный индикатор не должен ронять установку."""
        try:
            self._buf += chunk
            *parts, self._buf = _RE_EOL.split(self._buf)
            for raw in parts:
                stripped = _ANSI.sub("", raw).rstrip()
                if self._scan_in_cmd:
                    if stripped.endswith('" ...'):
                        self._scan_in_cmd = False
                    continue
                line = _RE_LOGPFX.sub("", stripped.strip())
                if not line:
                    continue
                if line.startswith('Executing custom command "'):
                    if not stripped.endswith('" ...'):
                        self._scan_in_cmd = True
                    self.stage.setText(tr("stage_config"))
                    continue

                m = _RE_PKGNUM.search(line)
                if m:
                    self.stage.setText(tr("stage_pkg") % (m.group(1), m.group(2)))
                    continue

                m = _RE_PROFILE.search(line)
                if m:
                    self.stage.setText(tr("stage_profile") % m.group(1))
                    continue

                m = _RE_PKGS.search(line)
                if m:
                    names = [n.strip().strip("'\"") for n in m.group(1).split(",")]
                    names = [n for n in names if n]
                    shown = ", ".join(names[:3])
                    if len(names) > 3:
                        shown += " +%d" % (len(names) - 3)
                    self.stage.setText(tr("stage_pkgs") % shown)
                    continue

                low = line.lower()
                for needle, key in _STAGE_HINTS:
                    if needle in low:
                        self.stage.setText(tr(key))
                        break
        except Exception:
            pass

    def _process_error(self, error: QProcess.ProcessError) -> None:
        if error == QProcess.ProcessError.FailedToStart:
            self._done(1, QProcess.ExitStatus.NormalExit)

    def _done(self, code: int, _status) -> None:
        if self._elapsed.isValid() and self._elapsed_timer.isActive():
            self._update_elapsed()
            self._elapsed_timer.stop()
        if self._logfile:
            self._logfile.close()
            self._logfile = None
        _persist_install_log()
        if self._dbuf:                     # Bug 68: последняя строка без перевода
            self._show([self._dbuf])
            self._dbuf = ""
        if self._wbuf:                     # v10: досылаем отложенный хвост
            self.log.moveCursor(QTextCursor.MoveOperation.End)
            self.log.insertPlainText(self._wbuf)
            self._wbuf = ""
        ok = code == 0
        self.bar.hide()
        self.stage.hide()
        self.status.setText(tr("progress_done") if ok else tr("progress_fail"))
        # Патч 72 (Bug 34в): и при ошибке — иначе из киоска не выйти
        self.reboot_btn.show()

    def retranslate(self) -> None:
        self.title.setText(tr("progress_title"))
        self.elapsed_label.setToolTip(tr("progress_elapsed"))
        self.elapsed_label.setAccessibleName(tr("progress_elapsed"))
        self.reboot_btn.setText(tr("reboot"))
