use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub const FREE_MIN_BYTES: u64 = 2 * 1024 * 1024;
pub const ESP_MIN_FREE: u64 = 20 * 1024 * 1024;
pub const LINUX_FS: &[&str] = &["ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs"];

pub fn is_fat(fs: &str) -> bool {
    let low = fs.to_ascii_lowercase();
    low.starts_with("fat") || low.starts_with("vfat") || low.starts_with("msdos")
}

pub fn is_linux_fs(fs: &str) -> bool {
    let low = fs.to_ascii_lowercase();
    LINUX_FS.contains(&low.as_str())
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct DiskHeader {
    pub path: String,
    pub size: u64,
    pub transport: String,
    pub logical_sector: u64,
    pub physical_sector: u64,
    pub table: String,
    pub model: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Part,
    Free,
}

#[derive(Clone, Debug)]
pub struct MapItem {
    pub kind: ItemKind,
    pub path: Option<String>,
    pub number: Option<u32>,
    pub start: u64,
    pub end: u64,
    pub size: u64,
    pub fstype: String,
    pub name: String,
    pub flags: Vec<String>,
    pub mounted: String,
}

#[derive(Clone, Debug, Default)]
pub struct DiskMap {
    pub disk: Option<DiskHeader>,
    pub items: Vec<MapItem>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskContext {
    pub esp_count: usize,
    pub esp_paths: HashSet<String>,
    /// Some(true) = найден загрузчик Windows, Some(false) = проверено и нет, None = проверить не удалось
    pub ms_boot: HashMap<String, Option<bool>>,
}

fn run_c_env(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn parse_bytes(s: &str) -> u64 {
    s.trim().trim_end_matches('B').parse::<u64>().unwrap_or(0)
}

pub fn part_path(disk: &str, number: u32) -> String {
    if disk.chars().last().is_some_and(|c| c.is_ascii_digit()) {
        format!("{disk}p{number}")
    } else {
        format!("{disk}{number}")
    }
}

pub fn parse_parted(text: &str) -> DiskMap {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() < 2 || lines[0] != "BYT;" {
        return DiskMap::default();
    }
    let head: Vec<&str> = lines[1].trim_end_matches(';').split(':').collect();
    if head.len() < 2 {
        return DiskMap::default();
    }
    let disk = DiskHeader {
        path: head[0].to_string(),
        size: parse_bytes(head[1]),
        transport: head.get(2).copied().unwrap_or("").to_string(),
        logical_sector: head.get(3).and_then(|s| s.parse().ok()).unwrap_or(512),
        physical_sector: head.get(4).and_then(|s| s.parse().ok()).unwrap_or(512),
        table: head.get(5).copied().unwrap_or("").to_string(),
        model: head.get(6).copied().unwrap_or("").to_string(),
    };

    let mut items = Vec::new();
    for line in &lines[2..] {
        let f: Vec<&str> = line.trim_end_matches(';').split(':').collect();
        if f.len() < 5 {
            continue;
        }
        let start = parse_bytes(f[1]);
        let end = parse_bytes(f[2]);
        let size = parse_bytes(f[3]);
        if f[4] == "free" {
            items.push(MapItem {
                kind: ItemKind::Free,
                path: None,
                number: None,
                start,
                end,
                size,
                fstype: String::new(),
                name: String::new(),
                flags: Vec::new(),
                mounted: String::new(),
            });
            continue;
        }
        let Ok(num) = f[0].parse::<u32>() else {
            continue;
        };
        let flags: Vec<String> = f
            .get(6)
            .copied()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        items.push(MapItem {
            kind: ItemKind::Part,
            path: Some(part_path(&disk.path, num)),
            number: Some(num),
            start,
            end,
            size,
            fstype: f[4].to_string(),
            name: f.get(5).copied().unwrap_or("").to_string(),
            flags,
            mounted: String::new(),
        });
    }
    items.sort_by_key(|i| i.start);
    DiskMap {
        disk: Some(disk),
        items,
    }
}

pub fn visible_items(m: &DiskMap) -> Vec<MapItem> {
    m.items
        .iter()
        .filter(|i| i.kind != ItemKind::Free || i.size >= FREE_MIN_BYTES)
        .cloned()
        .collect()
}

pub fn describe(item: &MapItem, ctx: &DiskContext) -> String {
    if item.kind == ItemKind::Free {
        return "Свободно".into();
    }
    let has_flag = |fl: &str| item.flags.iter().any(|x| x == fl);
    let fs = item.fstype.to_ascii_lowercase();
    let name = item.name.trim();

    if has_flag("msftres") {
        return "Служебный раздел Windows".into();
    }
    if has_flag("hidden") || has_flag("diag") {
        return "Восстановление Windows".into();
    }
    if has_flag("esp") && fs.starts_with("fat") {
        if let Some(ref p) = item.path {
            if ctx.ms_boot.get(p) == Some(&Some(true)) {
                return "Загрузчик Windows (EFI)".into();
            }
        }
        return "Загрузчик EFI".into();
    }
    if fs == "ntfs" {
        return if item.size > 50 * 1024_u64.pow(3) {
            "Windows (данные)".into()
        } else {
            "Раздел Windows".into()
        };
    }
    if is_linux_fs(&fs) {
        return format!("Linux ({fs})");
    }
    if fs.starts_with("linux-swap") {
        return "Подкачка".into();
    }
    if has_flag("msftdata") {
        return if item.size > 50 * 1024_u64.pow(3) {
            "Windows (данные)".into()
        } else {
            "Раздел данных Windows".into()
        };
    }
    if !name.is_empty() {
        return format!("Раздел «{name}»");
    }
    if fs.is_empty() {
        return "Без файловой системы".into();
    }
    fs
}

fn ci_lookup(base: &Path, target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(base).ok()?;
    for e in entries.flatten() {
        if let Some(name) = e.file_name().to_str() {
            if name.eq_ignore_ascii_case(target) {
                return Some(e.path());
            }
        }
    }
    None
}

fn make_temp_dir(prefix: &str) -> Option<PathBuf> {
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let dir = env::temp_dir().join(format!("{prefix}{pid}-{attempt}"));
        if fs::create_dir(&dir).is_ok() {
            return Some(dir);
        }
    }
    None
}

pub fn has_windows_loader(dev: &str) -> Option<bool> {
    let tmp = make_temp_dir("ouvert-esp-")?;
    let tmp_str = tmp.to_string_lossy().into_owned();
    let mounted = Command::new("mount")
        .args(["-o", "ro,nosuid,nodev,noexec", dev, &tmp_str])
        .status()
        .ok()
        .is_some_and(|s| s.success());
    let res = if !mounted {
        None
    } else {
        let mut cur = tmp.clone();
        let mut found = true;
        for part in ["EFI", "Microsoft", "Boot", "bootmgfw.efi"] {
            if let Some(next) = ci_lookup(&cur, part) {
                cur = next;
            } else {
                found = false;
                break;
            }
        }
        Some(found)
    };
    let _ = Command::new("umount").arg(&tmp_str).status();
    let _ = fs::remove_dir(&tmp);
    res
}

pub fn build_context(m: &DiskMap, probe: impl Fn(&str) -> Option<bool>) -> DiskContext {
    let mut ctx = DiskContext::default();
    for i in &m.items {
        if i.kind == ItemKind::Part
            && i.flags.iter().any(|f| f == "esp")
            && i.fstype.to_ascii_lowercase().starts_with("fat")
        {
            if let Some(ref p) = i.path {
                ctx.esp_paths.insert(p.clone());
                ctx.ms_boot.insert(p.clone(), probe(p));
            }
        }
    }
    ctx.esp_count = ctx.esp_paths.len();
    ctx
}

pub fn can_format(item: &MapItem, ctx: &DiskContext) -> (bool, &'static str) {
    if item.kind == ItemKind::Free {
        return (false, "Это свободное место");
    }
    let has_flag = |fl: &str| item.flags.iter().any(|x| x == fl);
    if has_flag("msftres") {
        return (false, "Служебный раздел Windows (MSR)");
    }
    if has_flag("hidden") || has_flag("diag") {
        return (false, "Раздел восстановления Windows");
    }
    if !item.mounted.is_empty() {
        return (false, "Раздел примонтирован");
    }
    if let Some(ref p) = item.path {
        if let Some(state) = ctx.ms_boot.get(p) {
            match state {
                Some(true) => return (false, "Здесь лежит загрузчик Windows"),
                None => return (false, "Не удалось проверить содержимое EFI-раздела"),
                Some(false) => {}
            }
        }
    }
    (true, "")
}

pub fn can_delete(item: &MapItem, ctx: &DiskContext) -> (bool, &'static str) {
    let (ok, why) = can_format(item, ctx);
    if !ok {
        return (ok, why);
    }
    if let Some(ref p) = item.path {
        if ctx.ms_boot.contains_key(p) && ctx.esp_count <= 1 {
            return (false, "Единственный EFI-раздел на диске");
        }
    }
    (true, "")
}

pub fn free_bytes(dev: &str) -> Option<u64> {
    let tmp = make_temp_dir("ouvert-free-")?;
    let tmp_str = tmp.to_string_lossy().into_owned();
    let mounted = Command::new("mount")
        .args(["-o", "ro,nosuid,nodev,noexec", dev, &tmp_str])
        .status()
        .ok()
        .is_some_and(|s| s.success());
    let res = if mounted {
        let c_path = CString::new(tmp_str.as_str()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
        if rc == 0 {
            Some(st.f_bavail * st.f_frsize)
        } else {
            None
        }
    } else {
        None
    };
    let _ = Command::new("umount").arg(&tmp_str).status();
    let _ = fs::remove_dir(&tmp);
    res
}

pub fn mount_target(dev: &str) -> String {
    let out = run_c_env("findmnt", &["-rn", "-o", "TARGET", "-S", dev]);
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn fill_mounted(m: &mut DiskMap) {
    for it in &mut m.items {
        if it.kind == ItemKind::Part {
            if let Some(ref p) = it.path {
                it.mounted = mount_target(p);
            }
        }
    }
}

pub fn human(n: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    if n >= GIB {
        format!("{:.1} ГиБ", n as f64 / GIB as f64)
    } else if n >= MIB {
        format!("{:.0} МиБ", n as f64 / MIB as f64)
    } else {
        format!("{n} Б")
    }
}

pub fn read_disk(disk: &str) -> DiskMap {
    parse_parted(&run_c_env(
        "parted",
        &["-m", disk, "unit", "B", "print", "free"],
    ))
}

// ─────────────────────── Режим стенда + кэши (partedit.py) ───────────────────────

fn env_set(name: &str) -> HashSet<String> {
    env::var(name)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn env_pairs(name: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in env::var(name).unwrap_or_default().split(',') {
        if let Some((k, v)) = pair.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

pub fn read_all(disk: &str) -> (DiskMap, DiskContext, Option<String>) {
    if let Ok(sample) = env::var("OUVERT_DISKMAP_SAMPLE") {
        if !sample.is_empty() {
            let mut m = fs::read_to_string(&sample)
                .map(|t| parse_parted(&t))
                .unwrap_or_default();
            if m.disk.is_none() {
                return (m, DiskContext::default(), Some(sample));
            }
            let ms = env_set("OUVERT_DISKMAP_MSBOOT");
            let ctx = build_context(&m, |dev| Some(ms.contains(dev)));
            let fake = env_pairs("OUVERT_DISKMAP_MOUNTED");
            for it in &mut m.items {
                if it.kind == ItemKind::Part {
                    if let Some(ref p) = it.path {
                        it.mounted = fake.get(p).cloned().unwrap_or_default();
                    }
                }
            }
            return (m, ctx, Some(sample));
        }
    }
    let mut m = read_disk(disk);
    if m.disk.is_none() {
        return (m, DiskContext::default(), None);
    }
    let ctx = build_context(&m, has_windows_loader);
    fill_mounted(&mut m);
    (m, ctx, None)
}

static PROTECT_CACHE: OnceLock<Mutex<HashMap<String, (HashMap<String, String>, bool)>>> =
    OnceLock::new();
static FREE_CACHE: OnceLock<Mutex<HashMap<String, Option<u64>>>> = OnceLock::new();

pub fn protection_map(disk: &str, force: bool) -> (HashMap<String, String>, bool) {
    let cache = PROTECT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if !force {
        if let Some(cached) = cache.lock().unwrap().get(disk).cloned() {
            return cached;
        }
    }
    let (m, ctx, _) = read_all(disk);
    let res = if m.disk.is_none() {
        (HashMap::new(), false)
    } else {
        let mut out = HashMap::new();
        for it in &m.items {
            if it.kind != ItemKind::Part {
                continue;
            }
            let (ok, why) = can_format(it, &ctx);
            if !ok {
                if let Some(ref p) = it.path {
                    out.insert(p.clone(), why.to_string());
                }
            }
        }
        (out, true)
    };
    cache.lock().unwrap().insert(disk.to_string(), res.clone());
    res
}

pub fn esp_free(dev: &str) -> Option<u64> {
    let cache = FREE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&val) = cache.lock().unwrap().get(dev) {
        return val;
    }
    let val = if env::var("OUVERT_DISKMAP_SAMPLE").is_ok_and(|s| !s.is_empty()) {
        env_pairs("OUVERT_DISKMAP_ESPFREE")
            .get(dev)
            .and_then(|s| s.parse::<u64>().ok())
    } else {
        free_bytes(dev)
    };
    cache.lock().unwrap().insert(dev.to_string(), val);
    val
}

pub fn forget(disk: Option<&str>) {
    if let Some(fc) = FREE_CACHE.get() {
        fc.lock().unwrap().clear();
    }
    if let Some(pc) = PROTECT_CACHE.get() {
        let mut g = pc.lock().unwrap();
        match disk {
            None => g.clear(),
            Some(d) => {
                g.remove(d);
            }
        }
    }
}

pub fn release_stale_mnt() -> bool {
    if env::var("OUVERT_DISKMAP_SAMPLE").is_ok_and(|s| !s.is_empty()) {
        return false;
    }
    if !Path::new("/run/archiso").exists() || unsafe { libc::geteuid() } != 0 {
        return false;
    }
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return false;
    };
    let has_mnt = mounts.lines().any(|line| {
        let mut parts = line.split_whitespace();
        let _ = parts.next();
        parts
            .next()
            .is_some_and(|t| t == "/mnt" || t.starts_with("/mnt/"))
    });
    if !has_mnt {
        return false;
    }
    let ok = Command::new("umount")
        .args(["-R", "/mnt"])
        .status()
        .is_ok_and(|s| s.success());
    forget(None);
    ok
}
