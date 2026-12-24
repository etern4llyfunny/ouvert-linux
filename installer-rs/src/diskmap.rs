use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::CString;
use std::fs;
use std::path::Path;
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

#[derive(Clone, Debug, PartialEq, Eq)]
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

fn parse_bytes(s: &str) -> Option<u64> {
    s.strip_suffix('B')?.parse().ok()
}

// В машинном выводе parted двоеточие в метке экранировано.
// При простом split(':') поля с флагами EFI/MSR смещаются.
fn fields(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut chars = line.strip_suffix(';')?.chars();
    while let Some(c) = chars.next() {
        match c {
            ':' => out.push(std::mem::take(&mut field)),
            '\\' => field.push(chars.next()?),
            _ => field.push(c),
        }
    }
    out.push(field);
    Some(out)
}

pub fn part_path(disk: &str, number: u32) -> String {
    if disk.chars().last().is_some_and(|c| c.is_ascii_digit()) {
        format!("{disk}p{number}")
    } else {
        format!("{disk}{number}")
    }
}

pub fn parse_parted(text: &str) -> DiskMap {
    checked_map(text).unwrap_or_default()
}

fn checked_map(text: &str) -> Option<DiskMap> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next()? != "BYT;" {
        return None;
    }
    let head = fields(lines.next()?)?;
    if head.len() < 7 || head[0].is_empty() {
        return None;
    }
    let disk = DiskHeader {
        path: head[0].clone(),
        size: parse_bytes(&head[1])?,
        transport: head[2].clone(),
        logical_sector: head[3].parse().ok()?,
        physical_sector: head[4].parse().ok()?,
        table: head[5].clone(),
        model: head[6].clone(),
    };
    if disk.size == 0 || disk.logical_sector == 0 {
        return None;
    }
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for line in lines {
        let f = fields(line)?;
        if f.len() < 5 {
            return None;
        }
        let start = parse_bytes(&f[1])?;
        let end = parse_bytes(&f[2])?;
        let size = parse_bytes(&f[3])?;
        if end >= disk.size || end.checked_sub(start)?.checked_add(1)? != size {
            return None;
        }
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
        let num: u32 = f[0].parse().ok()?;
        if num == 0 || !seen.insert(num) || f.len() != 7 {
            return None;
        }
        let flags: Vec<String> = f[6].split(',')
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
            name: f[5].clone(),
            flags,
            mounted: String::new(),
        });
    }
    items.sort_by_key(|i| i.start);
    Some(DiskMap { disk: Some(disk), items })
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

/// Только известные ФС и без воспроизведения журнала на сохраняемом разделе.
pub fn inspect_read_only<T>(dev: &str, fs_type: &str, read: impl FnOnce(&Path) -> Option<T>) -> Option<T> {
    if !crate::sys::is_live_root() {
        return None;
    }
    let (fs_type, extra) = match fs_type {
        "fat32" | "vfat" => ("vfat", ""),
        "ext2" => ("ext2", ""),
        "ext3" | "ext4" => (fs_type, ",noload"),
        "btrfs" | "xfs" | "f2fs" => (fs_type, ",norecovery"),
        _ => return None,
    };
    let options = format!("ro,nosuid,nodev,noexec,nosymfollow{extra}");
    let tmp = gtk4::glib::mkdtemp("/run/ouvert-probe-XXXXXX")?;
    let mounted = Command::new("mount")
        .args(["-t", fs_type, "-o", &options, "--", dev])
        .arg(&tmp)
        .status()
        .is_ok_and(|s| s.success());
    let result = if mounted {
        let value = read(&tmp);
        if !Command::new("umount").arg(&tmp).status().is_ok_and(|s| s.success()) {
            return None;
        }
        value
    } else {
        None
    };
    let _ = fs::remove_dir(tmp);
    result
}

pub fn has_windows_loader(dev: &str) -> Option<bool> {
    // vfat не различает регистр. Ошибка чтения не означает отсутствие файла.
    inspect_read_only(dev, "vfat", |root| root.join("EFI/Microsoft/Boot/bootmgfw.efi").try_exists().ok())
}

pub fn build_context(m: &DiskMap, probe: impl Fn(&str) -> Option<bool>) -> DiskContext {
    let mut ctx = DiskContext::default();
    for i in &m.items {
        if i.kind == ItemKind::Part
            && i.flags.iter().any(|f| f == "esp")
            && let Some(ref p) = i.path
        {
            ctx.esp_paths.insert(p.clone());
            let state = if is_fat(&i.fstype) { probe(p) } else { None };
            ctx.ms_boot.insert(p.clone(), state);
        }
    }
    // Старый ext4 с флагом esp или нечитаемый раздел не заменит рабочую ESP.
    ctx.esp_count = ctx.ms_boot.values().filter(|s| s.is_some()).count();
    ctx
}

pub fn can_format(item: &MapItem, ctx: &DiskContext) -> (bool, &'static str) {
    if item.kind == ItemKind::Free {
        return (false, "Это свободное место");
    }
    let has_flag = |fl: &str| item.flags.iter().any(|x| x == fl);
    if has_flag("bios_grub") {
        return (false, "Служебный раздел GRUB (BIOS)");
    }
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
    inspect_read_only(dev, "vfat", available_bytes)
}

pub fn available_bytes(root: &Path) -> Option<u64> {
    let c_path = CString::new(root.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    st.f_bavail.checked_mul(st.f_frsize)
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
    let Ok(out) = Command::new("parted")
        .args(["-sm", disk, "unit", "B", "print", "free"])
        .env("LC_ALL", "C")
        .output()
    else {
        return DiskMap::default();
    };
    let map = parse_parted(&String::from_utf8_lossy(&out.stdout));
    if map.disk.as_ref().is_some_and(|d| d.path == disk
        && (out.status.success() || (d.table == "unknown" && map.items.is_empty())))
    {
        map
    } else {
        DiskMap::default()
    }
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

static FREE_CACHE: OnceLock<Mutex<HashMap<String, Option<u64>>>> = OnceLock::new();

pub fn protection_map(disk: &str) -> (HashMap<String, String>, bool) {
    let (m, ctx, _) = read_all(disk);
    if m.disk.is_none() {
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
    }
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

pub fn forget() {
    if let Some(fc) = FREE_CACHE.get() {
        fc.lock().unwrap().clear();
    }
}

const FAILED_MOUNTS: &str = "/run/ouvert-failed.mounts";

fn target_mounts(text: &str) -> String {
    text.lines()
        .filter(|line| line.split_whitespace().nth(4)
            .is_some_and(|t| t == "/mnt" || t.starts_with("/mnt/")))
        .collect::<Vec<_>>().join("\n")
}

fn current_mounts() -> std::io::Result<String> {
    fs::read_to_string("/proc/self/mountinfo").map(|m| target_mounts(&m))
}

pub fn mnt_busy() -> bool {
    !current_mounts().is_ok_and(|m| m.is_empty())
}

/// Не размонтируем чужой /mnt на старте. Сравниваем ID и дерево монтирований
/// с тем, что осталось именно после нашей неудачной установки в этом Live.
pub fn remember_failed_mounts() {
    if let Ok(mounts) = current_mounts()
        && !mounts.is_empty()
    {
        let _ = fs::write(FAILED_MOUNTS, mounts);
    }
}

pub fn release_stale_mnt() -> bool {
    if !crate::sys::is_live_root() {
        return false;
    }
    let Ok(saved) = fs::read_to_string(FAILED_MOUNTS) else { return false };
    if saved.is_empty() || !current_mounts().is_ok_and(|now| now == saved) {
        return false;
    }
    let ok = Command::new("umount")
        .args(["-R", "/mnt"])
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        let _ = fs::remove_file(FAILED_MOUNTS);
        forget();
    }
    ok
}
