"""
hostcheck.py — проверка хоста перед установкой Ouvert из работающей системы
(хост-режим, этап 1). ТОЛЬКО ЧТЕНИЕ. Ни одной операции записи.

Что требуем в MVP:
  * Arch-based дистрибутив (ID=arch или arch в ID_LIKE);
  * UEFI;
  * корень на btrfs и НЕ в top-level (subvolid=5) — нужна раскладка @/@home;
  * корень не на dm-crypt/LVM (загрузку такого корня из соседнего subvolume
    пока не делаем);
  * смонтированный ESP (vfat на /efi, /boot/efi или /boot);
  * свободное место и утилиты установки;
  * имена @ouvert / @home-ouvert свободны.

Все разборщики — чистые функции от текста (тестируются на сохранённых
выводах), команды запускает только gather().
"""

import json
import os
import shutil
import subprocess
from dataclasses import dataclass, field

NEW_ROOT_SUBVOL = "@ouvert"
NEW_HOME_SUBVOL = "@home-ouvert"

HOST_MIN_FREE_GIB = 20
GIB = 2 ** 30

# Утилиты, без которых установка с хоста невозможна
REQUIRED_TOOLS = ("btrfs", "pacstrap", "arch-chroot", "genfstab", "archinstall")

ESP_TARGETS = ("/efi", "/boot/efi", "/boot")

OK, WARN, FAIL = "ok", "warn", "fail"


@dataclass
class Check:
    id: str
    level: str          # ok / warn / fail
    key: str            # ключ i18n
    detail: str = ""    # подставляется в %s


@dataclass
class HostReport:
    checks: list = field(default_factory=list)
    facts: dict = field(default_factory=dict)

    @property
    def ok(self) -> bool:
        return all(c.level != FAIL for c in self.checks)

    def add(self, id_, level, key, detail=""):
        self.checks.append(Check(id_, level, key, detail))


def _run(cmd):
    try:
        r = subprocess.run(
            cmd, capture_output=True, text=True, timeout=15,
            env={"LC_ALL": "C", "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"},
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    return r.stdout if r.returncode == 0 else None


# --- разборщики (чистые функции) ---

def parse_os_release(text: str) -> dict:
    out = {}
    for line in (text or "").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        out[k.strip()] = v.strip().strip('"').strip("'")
    return out


def is_arch_based(osr: dict) -> bool:
    ids = [osr.get("ID", "")] + osr.get("ID_LIKE", "").split()
    return "arch" in [i.lower() for i in ids]


def parse_findmnt(text: str) -> list:
    """findmnt -J -l -o TARGET,SOURCE,FSTYPE,OPTIONS,UUID -> плоский список."""
    try:
        data = json.loads(text or "")
    except ValueError:
        return []
    out = []

    def walk(items):
        for m in items or []:
            out.append({
                "target": m.get("target") or "",
                "source": m.get("source") or "",
                "fstype": m.get("fstype") or "",
                "options": m.get("options") or "",
                "uuid": m.get("uuid") or "",
            })
            walk(m.get("children"))

    walk(data.get("filesystems"))
    return out


def mount_options(opts: str) -> dict:
    out = {}
    for o in (opts or "").split(","):
        if "=" in o:
            k, v = o.split("=", 1)
            out[k] = v
        elif o:
            out[o] = ""
    return out


def source_device(source: str) -> str:
    """'/dev/nvme0n1p2[/@]' -> '/dev/nvme0n1p2' (btrfs дописывает subvol)."""
    return (source or "").split("[", 1)[0]


def parse_subvol_list(text: str) -> list:
    """btrfs subvolume list <mnt>:
         ID 256 gen 1234 top level 5 path @
       Путь берём ВСЁ после ' path ' — в имени могут быть пробелы."""
    out = []
    for line in (text or "").splitlines():
        if " path " not in line:
            continue
        head, path = line.split(" path ", 1)
        f = head.split()
        try:
            sid = int(f[f.index("ID") + 1])
            top = int(f[f.index("level") + 1])
        except (ValueError, IndexError):
            continue
        out.append({"id": sid, "top_level": top, "path": path.strip()})
    return out


def find_mount(mounts: list, target: str):
    # Последний выигрывает: при перекрытии виден верхний mount
    found = None
    for m in mounts:
        if m["target"] == target:
            found = m
    return found


# --- анализ ---

def analyze(osr: dict, mounts: list, subvols, uefi: bool,
            free_bytes, tools: dict, is_root: bool) -> HostReport:
    rep = HostReport()
    f = rep.facts

    name = osr.get("PRETTY_NAME") or osr.get("NAME") or "?"
    f["distro"] = name
    if is_arch_based(osr):
        rep.add("distro", OK, "hc_distro_ok", name)
    else:
        rep.add("distro", FAIL, "hc_distro_bad", name)

    rep.add("uefi", OK if uefi else FAIL, "hc_uefi_ok" if uefi else "hc_uefi_bad")

    rep.add("root_user", OK if is_root else FAIL,
            "hc_root_ok" if is_root else "hc_root_bad")

    root = find_mount(mounts, "/")
    if not root:
        rep.add("rootfs", FAIL, "hc_rootfs_unknown")
        return rep

    dev = source_device(root["source"])
    opts = mount_options(root["options"])
    f.update(device=dev, uuid=root["uuid"], fstype=root["fstype"])

    if root["fstype"] != "btrfs":
        rep.add("rootfs", FAIL, "hc_rootfs_not_btrfs", root["fstype"] or "?")
        return rep
    rep.add("rootfs", OK, "hc_rootfs_btrfs", dev)

    subvol = opts.get("subvol", "").lstrip("/")
    f["root_subvol"] = subvol
    if opts.get("subvolid") == "5" or not subvol:
        rep.add("layout", FAIL, "hc_layout_toplevel")
    else:
        rep.add("layout", OK, "hc_layout_ok", subvol)

    if dev.startswith("/dev/mapper/") or dev.startswith("/dev/dm-"):
        rep.add("crypt", FAIL, "hc_crypt", dev)

    if subvols is None:
        rep.add("subvols", FAIL, "hc_subvols_unknown")
    else:
        top = {s["path"] for s in subvols if s["top_level"] == 5}
        f["subvols"] = sorted(top)
        home = find_mount(mounts, "/home")
        home_sv = ""
        if home and home["fstype"] == "btrfs" and source_device(home["source"]) == dev:
            home_sv = mount_options(home["options"]).get("subvol", "").lstrip("/")
        f["home_subvol"] = home_sv
        if home_sv:
            rep.add("home", OK, "hc_home_ok", home_sv)
        else:
            rep.add("home", WARN, "hc_home_none")
        busy = [n for n in (NEW_ROOT_SUBVOL, NEW_HOME_SUBVOL) if n in top]
        if busy:
            rep.add("names", FAIL, "hc_names_busy", ", ".join(busy))
        else:
            rep.add("names", OK, "hc_names_ok")

    esp = None
    for t in ESP_TARGETS:
        m = find_mount(mounts, t)
        if m and m["fstype"] == "vfat":
            esp = m
            break
    if esp:
        f["esp"] = esp["target"]
        rep.add("esp", OK, "hc_esp_ok", esp["target"])
    else:
        rep.add("esp", FAIL, "hc_esp_none")

    # Где лежат ядра хоста: внутри корня (хорошо) или на общем разделе
    boot = find_mount(mounts, "/boot")
    if not boot:
        f["boot"] = "in_root"
        rep.add("boot", OK, "hc_boot_in_root")
    else:
        f["boot"] = "esp" if boot["fstype"] == "vfat" else "separate"
        rep.add("boot", WARN, "hc_boot_shared", boot["target"])

    if free_bytes is None:
        rep.add("space", WARN, "hc_space_unknown")
    else:
        gib = free_bytes / GIB
        f["free_gib"] = round(gib, 1)
        lvl = OK if gib >= HOST_MIN_FREE_GIB else FAIL
        rep.add("space", lvl, "hc_space_ok" if lvl == OK else "hc_space_low",
                f"{gib:.1f}")

    missing = [t for t in REQUIRED_TOOLS if not tools.get(t)]
    if missing:
        rep.add("tools", FAIL, "hc_tools_missing", " ".join(missing))
    else:
        rep.add("tools", OK, "hc_tools_ok")

    return rep


# --- сбор с живой системы ---

def gather() -> HostReport:
    try:
        with open("/etc/os-release", encoding="utf-8") as fh:
            osr = parse_os_release(fh.read())
    except OSError:
        osr = {}

    mounts = parse_findmnt(_run(
        ["findmnt", "-J", "-l", "-o", "TARGET,SOURCE,FSTYPE,OPTIONS,UUID"]))

    out = _run(["btrfs", "subvolume", "list", "/"])
    subvols = parse_subvol_list(out) if out is not None else None

    try:
        st = os.statvfs("/")
        free = st.f_bavail * st.f_frsize
    except OSError:
        free = None

    tools = {t: bool(shutil.which(t)) for t in REQUIRED_TOOLS}

    return analyze(osr, mounts, subvols, os.path.isdir("/sys/firmware/efi"),
                   free, tools, os.geteuid() == 0)


if __name__ == "__main__":
    from i18n import tr
    r = gather()
    for c in r.checks:
        msg = tr(c.key)
        if "%s" in msg:
            msg = msg % c.detail
        print(f"[{c.level:4}] {msg}")
    print(json.dumps(r.facts, ensure_ascii=False, indent=2))
    raise SystemExit(0 if r.ok else 1)
