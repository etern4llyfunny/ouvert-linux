use std::collections::HashSet;
use std::env;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::diskmap::{self, DiskContext, DiskMap, ItemKind, MapItem};

pub const ALIGN: u64 = 1024 * 1024;
pub const MIN_CREATE: u64 = 8 * 1024 * 1024;
pub const SLACK: u64 = 1024 * 1024;

pub fn align_range(start: u64, end: u64) -> (u64, u64) {
    let s = start.div_ceil(ALIGN) * ALIGN;
    let e = ((end + 1) / ALIGN) * ALIGN;
    (s, e.saturating_sub(1))
}

pub fn eff_range(item: &MapItem) -> (u64, u64) {
    let (s, e) = align_range(item.start, item.end);
    let avail = if e >= s { e - s + 1 } else { 0 };
    (s, avail)
}

/// Разбирает «40G», «512M», «1,5G», «3.5 ГиБ», «2048» (МиБ) -> байты (Bug 37).
pub fn parse_size(text: &str) -> Option<u64> {
    let mut s = String::new();
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            continue;
        }
        let c = match ch {
            ',' => '.',
            'к' | 'К' => 'k',
            'м' | 'М' => 'm',
            'г' | 'Г' => 'g',
            'т' | 'Т' => 't',
            'б' | 'Б' => 'b',
            'и' | 'И' => 'i',
            other => other.to_ascii_lowercase(),
        };
        s.push(c);
    }
    if s.is_empty() {
        return None;
    }
    if s.ends_with("ib") {
        s.truncate(s.len() - 2);
    } else if s.ends_with('b') {
        s.truncate(s.len() - 1);
    }
    let mut mult = 1024_f64.powi(2);
    if let Some(last) = s.chars().last() {
        let m = match last {
            'k' => Some(1024_f64),
            'm' => Some(1024_f64.powi(2)),
            'g' => Some(1024_f64.powi(3)),
            't' => Some(1024_f64.powi(4)),
            _ => None,
        };
        if let Some(unit) = m {
            mult = unit;
            s.pop();
        }
    }
    let val: f64 = s.parse().ok()?;
    if val <= 0.0 || !val.is_finite() {
        return None;
    }
    Some((val * mult) as u64)
}

fn allow_list() -> HashSet<String> {
    env::var("OUVERT_PARTOPS_ALLOW")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn write_allowed(disk: &str) -> (bool, String) {
    if env::var("OUVERT_DISKMAP_SAMPLE").is_ok_and(|s| !s.is_empty()) {
        return (
            false,
            "Включён режим стенда: данные берутся из файла, а не с диска. Запись запрещена.".into(),
        );
    }
    if unsafe { libc::geteuid() } != 0 {
        return (false, "Для изменения разделов нужны права root.".into());
    }
    let allow = allow_list();
    if !allow.is_empty() {
        if allow.contains(disk) {
            return (true, String::new());
        }
        return (
            false,
            format!("Устройство {disk} не входит в список разрешённых для отладки (OUVERT_PARTOPS_ALLOW)."),
        );
    }
    if !Path::new("/run/archiso").exists() {
        return (
            false,
            "Изменять разделы можно только при загрузке с диска Ouvert Linux, а не из установленной системы.".into(),
        );
    }
    (true, String::new())
}

fn require_gate(disk: &str) -> Result<(), String> {
    let (ok, why) = write_allowed(disk);
    if !ok {
        return Err(why);
    }
    let meta = std::fs::metadata(disk).map_err(|_| format!("Устройство {disk} не найдено."))?;
    if !meta.file_type().is_block_device() {
        return Err(format!("{disk} — не блочное устройство."));
    }
    let ends_digit = disk.chars().last().is_some_and(|c| c.is_ascii_digit());
    let is_loop = disk.contains("loop") && disk.trim_end_matches(|c: char| c.is_ascii_digit()).ends_with("loop");
    if ends_digit && !is_loop && !disk.contains("nvme") && !disk.contains("mmcblk") {
        return Err(format!("{disk} похоже на раздел, а не на диск."));
    }
    Ok(())
}

fn run_op(cmd: &[&str], what: &str) -> Result<String, String> {
    let out = Command::new(cmd[0])
        .args(&cmd[1..])
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .output()
        .map_err(|_| format!("{what}: программа {} не найдена.", cmd[0]))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let raw = if !stderr.trim().is_empty() { stderr } else { stdout };
        let tail = raw
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .map(str::trim)
            .unwrap_or("ошибка выполнения");
        return Err(format!("{what}: {tail}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn settle() {
    let _ = Command::new("udevadm")
        .args(["settle", "--timeout=10"])
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .status();
}

fn wait_dev(path: &str) -> bool {
    for _ in 0..40 {
        if Path::new(path).exists() {
            return true;
        }
        thread::sleep(Duration::from_millis(250));
    }
    false
}

fn fresh(disk: &str) -> Result<(DiskMap, DiskContext), String> {
    let mut m = diskmap::read_disk(disk);
    if m.disk.is_none() {
        return Err(format!("Не удалось прочитать таблицу разделов {disk}."));
    }
    let ctx = diskmap::build_context(&m, diskmap::has_windows_loader);
    diskmap::fill_mounted(&mut m);
    Ok((m, ctx))
}

fn numbers(m: &DiskMap) -> HashSet<u32> {
    m.items
        .iter()
        .filter(|i| i.kind == ItemKind::Part)
        .filter_map(|i| i.number)
        .collect()
}

fn part_arg(table: &str, fs_key: &str, want_esp: bool) -> &'static str {
    let t = table.to_ascii_lowercase();
    if t == "msdos" || t == "mbr" {
        return "primary";
    }
    if want_esp {
        "EFI"
    } else if fs_key == "swap" || fs_key == "linux-swap" {
        "swap"
    } else {
        "Linux"
    }
}

pub fn create(disk: &str, start: u64, end: u64, fs: Option<&str>) -> Result<String, String> {
    require_gate(disk)?;
    let fs_key = fs.unwrap_or("").trim().to_ascii_lowercase();
    let mkfs_cmd: Option<&[&str]> = if fs_key.is_empty() {
        None
    } else {
        Some(match fs_key.as_str() {
            "fat32" | "vfat" | "fat" => &["mkfs.fat", "-F32"],
            "ext2" => &["mkfs.ext2", "-F"],
            "ext3" => &["mkfs.ext3", "-F"],
            "ext4" => &["mkfs.ext4", "-F"],
            "btrfs" => &["mkfs.btrfs", "-f"],
            "xfs" => &["mkfs.xfs", "-f"],
            "f2fs" => &["mkfs.f2fs", "-f"],
            "linux-swap" | "swap" => &["mkswap"],
            _ => return Err(format!("Файловая система «{fs_key}» не поддерживается.")),
        })
    };

    let (s, e) = align_range(start, end);
    if e < s || e - s + 1 < MIN_CREATE {
        return Err(format!(
            "После выравнивания остаётся {} — слишком мало, нужно хотя бы {}.",
            diskmap::human(e.saturating_sub(s)),
            diskmap::human(MIN_CREATE)
        ));
    }

    let (before, _) = fresh(disk)?;
    let hole_ok = before
        .items
        .iter()
        .any(|it| it.kind == ItemKind::Free && it.start <= s && it.end >= e);
    if !hole_ok {
        return Err("Выбранный участок больше не свободен — таблица разделов изменилась. Обнови карту диска и повтори.".into());
    }

    let old_nums = numbers(&before);
    let ptype = match fs_key.as_str() {
        "fat32" | "vfat" | "fat" => "fat32",
        "fat16" => "fat16",
        "ntfs" => "ntfs",
        "linux-swap" | "swap" => "linux-swap",
        _ => "ext4",
    };
    let table = before
        .disk
        .as_ref()
        .map(|d| d.table.as_str())
        .unwrap_or("");
    let t_low = table.to_ascii_lowercase();
    let want_esp = diskmap::is_fat(&fs_key) && t_low != "msdos" && t_low != "mbr";
    let parg = part_arg(table, &fs_key, want_esp);
    let sb = format!("{s}B");
    let eb = format!("{e}B");

    run_op(
        &["parted", "-s", "-a", "optimal", disk, "mkpart", parg, ptype, &sb, &eb],
        "Создание раздела",
    )?;
    settle();

    let (after, _) = fresh(disk)?;
    let diff: Vec<u32> = numbers(&after).difference(&old_nums).copied().collect();
    if diff.len() != 1 {
        return Err(format!(
            "Раздел создан, но опознать его не удалось: в таблице появилось разделов — {}.",
            diff.len()
        ));
    }
    let number = diff[0];
    let path = after
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Part && i.number == Some(number))
        .and_then(|i| i.path.clone())
        .ok_or_else(|| "Не найден путь нового раздела.".to_string())?;

    if !wait_dev(&path) {
        return Err(format!(
            "Раздел {path} создан, но устройство не появилось в системе. Нажмите на логотип вверху слева → «Перезагрузить»."
        ));
    }

    if want_esp {
        let num_s = number.to_string();
        run_op(
            &["parted", "-s", disk, "set", &num_s, "esp", "on"],
            "Установка флага EFI",
        )?;
        settle();
    }

    if let Some(mkfs) = mkfs_cmd {
        let mut args: Vec<&str> = mkfs.to_vec();
        args.push(&path);
        run_op(&args, &format!("Создание файловой системы {fs_key}"))?;
        settle();
    }

    Ok(path)
}

pub fn mklabel(disk: &str, table: &str) -> Result<String, String> {
    require_gate(disk)?;
    if table != "gpt" && table != "msdos" {
        return Err(format!("Неизвестный тип таблицы разделов: {table}."));
    }
    let m = diskmap::read_disk(disk);
    let cur = m.disk.as_ref().map(|d| d.table.as_str()).unwrap_or("");
    if !cur.is_empty() && cur != "unknown" && cur != "loop" {
        return Err(format!(
            "На {disk} уже есть таблица разделов ({cur}). Создание новой стёрло бы все разделы — операция отменена."
        ));
    }
    run_op(
        &["parted", "-s", disk, "mklabel", table],
        "Создание таблицы разделов",
    )?;
    settle();
    Ok(format!("{disk}: создана таблица разделов {table}."))
}

pub fn delete(disk: &str, number: u32) -> Result<String, String> {
    require_gate(disk)?;
    let (m, ctx) = fresh(disk)?;
    let item = m
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Part && i.number == Some(number))
        .ok_or_else(|| {
            format!("Раздела №{number} на диске больше нет — таблица изменилась. Обнови карту диска.")
        })?;
    let (ok, why) = diskmap::can_delete(item, &ctx);
    if !ok {
        return Err(format!("Этот раздел удалять нельзя: {why}."));
    }
    let label = format!(
        "{} — {}, {}",
        item.path.as_deref().unwrap_or("?"),
        diskmap::human(item.size),
        diskmap::describe(item, &ctx)
    );
    let num_s = number.to_string();
    run_op(&["parted", "-s", disk, "rm", &num_s], "Удаление раздела")?;
    settle();

    let (check, _) = fresh(disk)?;
    if check
        .items
        .iter()
        .any(|i| i.kind == ItemKind::Part && i.number == Some(number))
    {
        return Err(format!(
            "parted отчитался об удалении, но раздел №{number} всё ещё в таблице."
        ));
    }
    Ok(label)
}
