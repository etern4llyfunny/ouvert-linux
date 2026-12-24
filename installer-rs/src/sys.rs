use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use crate::state::{DiskInfo, ManualPart, PKG_USERS};

#[derive(Deserialize)]
struct LsblkOut {
    #[serde(default)]
    blockdevices: Vec<LsblkDev>,
}

#[derive(Deserialize)]
struct LsblkDev {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    start: Option<u64>,
    #[serde(default)]
    model: Option<String>,
    #[serde(rename = "type", default)]
    dev_type: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    rm: bool,
    #[serde(default)]
    fstype: Option<String>,
    #[serde(default)]
    fsver: Option<String>,
    #[serde(default)]
    parttype: Option<String>,
    #[serde(default)]
    partuuid: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(rename = "disk-seq", default)]
    disk_seq: Option<u64>,
    #[serde(default)]
    ro: Option<bool>,
    #[serde(default)]
    mountpoints: Option<Vec<Option<String>>>,
    #[serde(rename = "log-sec", default)]
    log_sec: Option<u64>,
    #[serde(default)]
    children: Vec<LsblkDev>,
}

pub fn is_uefi() -> bool {
    Path::new("/sys/firmware/efi").exists()
}

pub fn is_live_root() -> bool {
    Path::new("/run/archiso").is_dir()
        && !std::env::args_os().any(|a| a == "--smoke-test" || a == "--dump-screenshots")
        && unsafe { libc::geteuid() } == 0
        && std::env::var_os("OUVERT_DISKMAP_SAMPLE").is_none_or(|s| s.is_empty())
}

pub fn has_nvidia_gpu_in(pci_devices_dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(pci_devices_dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let dir = entry.path();
        let Ok(vendor) = fs::read_to_string(dir.join("vendor")) else {
            continue;
        };
        if !vendor.trim().eq_ignore_ascii_case("0x10de") {
            continue;
        }
        let Ok(class) = fs::read_to_string(dir.join("class")) else {
            continue;
        };
        if class.trim().to_ascii_lowercase().starts_with("0x03") {
            return true;
        }
    }
    false
}

pub fn has_nvidia_gpu() -> bool {
    has_nvidia_gpu_in(Path::new("/sys/bus/pci/devices"))
}

fn disk_tree() -> Vec<LsblkDev> {
    let Ok(out) = Command::new("lsblk")
        .args(["-J", "-b", "-o", "NAME,SIZE,MODEL,TYPE,PATH,RM,RO,MOUNTPOINTS,DISK-SEQ,LOG-SEC"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    serde_json::from_slice::<LsblkOut>(&out.stdout)
        .map(|p| p.blockdevices)
        .unwrap_or_default()
}

impl LsblkDev {
    fn idle(&self) -> bool {
        self.ro == Some(false)
            && self.mountpoints.as_ref().is_some_and(|mounts| {
                mounts.iter().flatten().all(|m| m.is_empty())
            })
            // Вложенные dm-crypt, LVM и RAID тоже означают занятое устройство.
            && self.children.iter().all(|d| d.dev_type == "part" && d.idle())
    }

    fn target(&self) -> Option<DiskInfo> {
        if self.dev_type != "disk" || self.name.starts_with("zram")
            || self.name.starts_with("fd") || self.path != format!("/dev/{}", self.name)
            || self.size? == 0 || !self.idle() || !matches!(self.log_sec?, 512 | 4096)
        {
            return None;
        }
        Some(DiskInfo {
            path: self.path.clone(),
            size_bytes: self.size?,
            model: self.model.as_deref().unwrap_or_default().trim().to_string(),
            removable: self.rm,
            sector_size: self.log_sec?,
            sequence: self.disk_seq?,
        })
    }
}

/// Не предлагаем смонтированные диски (включая сам Live-носитель).
pub fn list_disks() -> Vec<DiskInfo> {
    disk_tree().iter().filter_map(LsblkDev::target).collect()
}

pub fn map_lsblk_fs(fstype: &str, fsver: &str) -> String {
    let f = fstype.trim().to_ascii_lowercase();
    if f.is_empty() {
        return String::new();
    }
    if f == "vfat" {
        let v = fsver.to_ascii_uppercase();
        if v.contains("16") {
            return "fat16".into();
        }
        if v.contains("12") {
            return "fat12".into();
        }
        return "fat32".into();
    }
    if f == "swap" {
        return "linux-swap".into();
    }
    const VALID: &[&str] = &[
        "btrfs", "ext2", "ext3", "ext4", "f2fs", "fat12", "fat16", "fat32", "ntfs", "xfs",
    ];
    if VALID.contains(&f.as_str()) {
        f
    } else {
        String::new()
    }
}

pub fn list_partitions(disk: &str) -> Vec<ManualPart> {
    let Ok(out) = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,SIZE,START,FSTYPE,FSVER,TYPE,PARTTYPE,PARTUUID,UUID",
            disk,
        ])
        .output()
    else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_slice::<LsblkOut>(&out.stdout) else {
        return Vec::new();
    };
    let [root] = parsed.blockdevices.as_slice() else { return Vec::new() };
    if !out.status.success() || root.path != disk {
        return Vec::new();
    }
    root.children.iter().filter(|n| n.dev_type == "part").filter_map(|n| {
        let raw = n.fstype.as_deref().unwrap_or("").trim().to_string();
        Some(ManualPart {
            path: n.path.clone(),
            size: n.size?,
            start: n.start?.checked_mul(512)?,
            cur_fs: map_lsblk_fs(&raw, n.fsver.as_deref().unwrap_or("")),
            raw_fs: raw,
            parttype: n.parttype.clone().unwrap_or_default(),
            part_uuid: n.partuuid.clone(),
            fs_uuid: n.uuid.clone(),
            mountpoint: None,
            format: false,
            fs: "ext4".into(),
        })
    }).collect()
}

pub fn network_available() -> bool {
    [
        "https://geo.mirror.pkgbuild.com/core/os/x86_64/core.db",
        "https://archlinux.org/",
        "https://github.com/",
    ].iter().any(|url| probe_url(url))
}

fn probe_url(url: &str) -> bool {
    Command::new("curl")
        .args(["-q", "--head", "--silent", "--fail", "--location",
            "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "4",
            "--output", "/dev/null", "--connect-timeout", "3", "--max-time", "5", url])
        .status()
        .is_ok_and(|s| s.success())
}

/// Убирает CSI/OSC/двухсимвольные ANSI-последовательности (Bug 68).
pub fn strip_ansi(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if i + 1 >= bytes.len() {
                break;
            }
            let next = bytes[i + 1];
            if next == b'[' {
                i += 2;
                while i < bytes.len() && (0x30..=0x3F).contains(&bytes[i]) {
                    i += 1;
                }
                while i < bytes.len() && (0x20..=0x2F).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && (0x40..=0x7E).contains(&bytes[i]) {
                    i += 1;
                }
                continue;
            } else if next == b']' {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            } else if (0x40..=0x5A).contains(&next)
                || next == b'\\'
                || (0x5D..=0x5F).contains(&next)
            {
                i += 2;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Карта часовых поясов `Регион -> [Город]` (включая двухсегментные вроде `Argentina/Buenos_Aires`).
pub fn load_timezones() -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let base = Path::new("/usr/share/zoneinfo");
    const SKIP_TOP: &[&str] = &[
        "Etc",
        "SystemV",
        "US",
        "posix",
        "right",
        "posixrules",
        "localtime",
        "leap-seconds.list",
        "leapseconds",
        "tzdata.zi",
        "zone.tab",
        "zone1970.tab",
        "iso3166.tab",
        "SECURITY",
    ];
    if let Ok(entries) = fs::read_dir(base) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(region) = entry.file_name().to_str().map(String::from) else {
                continue;
            };
            if SKIP_TOP.contains(&region.as_str()) {
                continue;
            }
            let mut cities = Vec::new();
            collect_zone_files(&path, "", &mut cities);
            if !cities.is_empty() {
                cities.sort();
                map.insert(region, cities);
            }
        }
    }
    if map.is_empty() {
        map.insert("Europe".into(), vec!["London".into(), "Moscow".into()]);
    }
    map
}

fn collect_zone_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Some(name) = e.file_name().to_str().map(String::from) else {
            continue;
        };
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if p.is_dir() {
            collect_zone_files(&p, &rel, out);
        } else if p.is_file() {
            out.push(rel);
        }
    }
}

/// Занятые системные имена пользователей и групп (Патч 70, Bug 70).
pub fn taken_user_names() -> HashSet<String> {
    let mut set: HashSet<String> = PKG_USERS.iter().map(|s| (*s).to_string()).collect();
    for file in ["/etc/passwd", "/etc/group"] {
        if let Ok(txt) = fs::read_to_string(file) {
            for line in txt.lines() {
                if let Some((name, _)) = line.split_once(':') {
                    if !name.is_empty() {
                        set.insert(name.to_string());
                    }
                }
            }
        }
    }
    set
}

pub fn valid_username_fmt(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    let first_ok = bytes[0].is_ascii_lowercase() || bytes[0] == b'_';
    if !first_ok {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub fn valid_hostname_fmt(host: &str) -> bool {
    let bytes = host.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'-')
}
