use std::collections::HashSet;
use std::env;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::diskmap::{self, DiskContext, DiskMap, ItemKind, MapItem};
use crate::i18n::tr;
use crate::state::{DiskInfo, InstallState, Lang, ManualPart, PartMode};
use crate::sys;

pub const ALIGN: u64 = 1024 * 1024;
pub const MIN_CREATE: u64 = 8 * 1024 * 1024;
pub const SLACK: u64 = 1024 * 1024;

pub fn align_range(start: u64, end: u64) -> (u64, u64) {
    let Some(s) = start.div_ceil(ALIGN).checked_mul(ALIGN) else {
        return (1, 0);
    };
    let e = end.checked_add(1).map_or(u64::MAX, |n| n / ALIGN * ALIGN);
    if e <= s { (1, 0) } else { (s, e - 1) }
}

pub fn eff_range(item: &MapItem) -> (u64, u64) {
    let (s, e) = align_range(item.start, item.end);
    let avail = if e >= s { e - s + 1 } else { 0 };
    (s, avail)
}

/// Разбирает «40G», «512M», «1,5G», «3.5 ГиБ», «2048» (МиБ) -> байты (Bug 37).
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text.find(|ch: char| !ch.is_ascii_digit() && !matches!(ch, ',' | '.'))
        .unwrap_or(text.len());
    let number = text[..end].replace(',', ".");
    let unit = text[end..].trim_start().to_lowercase();
    let factor: u128 = match unit.as_str() {
        "k" | "kb" | "kib" | "к" | "кб" | "киб" => 1 << 10,
        "" | "m" | "mb" | "mib" | "м" | "мб" | "миб" => 1 << 20,
        "g" | "gb" | "gib" | "г" | "гб" | "гиб" => 1 << 30,
        "t" | "tb" | "tib" | "т" | "тб" | "тиб" => 1 << 40,
        _ => return None,
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((&number, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let scale = 10_u128.checked_pow(fraction.len().try_into().ok()?)?;
    let raw: u128 = format!("{whole}{fraction}").parse().ok()?;
    let bytes = u64::try_from(raw.checked_mul(factor)? / scale).ok()?;
    (bytes > 0).then_some(bytes)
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

pub fn require_gate(target: &DiskInfo, lang: Lang) -> Result<(), String> {
    if !sys::is_live_root() {
        return Err(tr(lang, "not_live").into());
    }
    let allowed = allow_list();
    if !allowed.is_empty() && !allowed.contains(&target.path) {
        return Err(format!("{}: OUVERT_PARTOPS_ALLOW", target.path));
    }
    if !std::fs::symlink_metadata(&target.path).is_ok_and(|m| m.file_type().is_block_device())
        || !sys::list_disks().contains(target)
    {
        return Err(tr(lang, "disk_changed").into());
    }
    Ok(())
}

// Старые установщики выставляли parted boot и на отдельном ext4 /boot.
// В GPT это даёт тип ESP. Не снимаем защиту форматирования и удаления:
// допускаем только повторное использование проверенного Linux /boot.
fn legacy_boot_candidate(part: &ManualPart, item: &MapItem, separate_efi: bool) -> bool {
    separate_efi
        && part.mountpoint.as_deref() == Some("/boot")
        && !part.format
        && part.cur_fs == "ext4" && part.raw_fs == "ext4" && item.fstype == "ext4"
        && part.parttype.eq_ignore_ascii_case("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
        && item.flags.iter().any(|f| f == "esp")
}

fn linux_boot_files(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else { return false };
    let mut kernel = false;
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.eq_ignore_ascii_case(b"EFI") || bytes.eq_ignore_ascii_case(b"etc") {
            return false;
        }
        kernel |= bytes.starts_with(b"vmlinuz-") && entry.file_type().is_ok_and(|t| t.is_file());
    }
    kernel && root.join("grub/grub.cfg").is_file()
}

// 10_linux ищет несколько вариантов initrd раньше штатного initramfs
// и добавляет отдельные пункты для fallback и booster. Проверяем до
// форматирования корня. Чужие образы не перемещаем и не удаляем.
fn boot_conflict(root: &Path, kernels: &[&str]) -> Option<String> {
    let conflict = |path: &str, alternate: bool| match std::fs::symlink_metadata(root.join(path)) {
        Ok(_) if alternate => true,
        Ok(meta) if path == "grub" => !meta.is_dir(),
        Ok(meta) => !meta.is_file(),
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    };
    for path in ["grub", "grub/grub.cfg", "grub/grub.cfg.new", "grub/grubenv",
                 "intel-ucode.img", "amd-ucode.img"] {
        if conflict(path, false) {
            return Some(path.into());
        }
    }
    for pkg in kernels {
        for path in [format!("vmlinuz-{pkg}"), format!("initramfs-{pkg}.img")] {
            if conflict(&path, false) {
                return Some(path);
            }
        }
        for path in [
            format!("initrd.img-{pkg}"), format!("initrd-{pkg}.img"),
            format!("initrd-{pkg}.img.old"), format!("initrd-{pkg}.gz"),
            format!("initrd-{pkg}.gz.old"), format!("initrd-{pkg}"),
            format!("initramfs-{pkg}-fallback.img"), format!("booster-{pkg}.img"),
        ] {
            if conflict(&path, true) {
                return Some(path);
            }
        }
    }
    None
}

fn clean_root(root: &Path) -> Option<bool> {
    // Btrfs может быть смонтирована на верхнем уровне вместо старого @.
    // Не смешиваем старую ОС и её fstab с результатом новой установки.
    for dir in ["", "@", "@root", "@rootfs", "rootfs"] {
        for marker in ["etc/fstab", "etc/os-release", "usr/lib/os-release", "var/lib/pacman/local"] {
            if root.join(dir).join(marker).try_exists().ok()? {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Перечитываем и lsblk, и parted после подтверждения, не доверяя кэшу UI.
pub fn verify_target(plan: &InstallState) -> Result<(), String> {
    let lang = plan.lang;
    let disk = plan.disk.as_ref().ok_or_else(|| tr(lang, "err_no_disk").to_string())?;
    require_gate(disk, lang)?;
    if diskmap::mnt_busy() {
        return Err(tr(lang, "mnt_busy").into());
    }
    if plan.part_mode == PartMode::Wipe {
        return Ok(());
    }
    let parts = sys::list_partitions(&disk.path);
    let (map, ctx) = fresh(&disk.path)?;
    let Some(header) = &map.disk else { return Err(tr(lang, "warn_no_probe").into()) };
    if header.path != disk.path || header.size != disk.size_bytes
        || header.logical_sector != disk.sector_size
        || parts.len() != plan.manual_parts.len()
        || !plan.manual_parts.iter().all(|p| parts.iter().any(|q| p.same_partition(q)))
    {
        return Err(tr(lang, "disk_changed").into());
    }
    let uefi = sys::is_uefi();
    if !matches!(header.table.as_str(), "gpt" | "msdos")
        || (!uefi && header.table == "gpt"
            && !map.items.iter().any(|p| p.flags.iter().any(|f| f == "bios_grub")))
    {
        return Err(tr(lang, "unsupported_table").into());
    }
    let separate = uefi && plan.separate_efi();
    for part in &plan.manual_parts {
        let Some(mp) = part.mountpoint.as_deref() else { continue };
        let item = map.items.iter()
            .find(|i| i.path.as_ref() == Some(&part.path) && i.start == part.start && i.size == part.size)
            .ok_or_else(|| tr(lang, "disk_changed").to_string())?;
        let esp = uefi && (mp == "/efi" || (mp == "/boot" && !separate));
        let shared = esp && mp == "/efi" && !part.format
            && ctx.ms_boot.get(&part.path) == Some(&Some(true));
        let legacy = legacy_boot_candidate(part, item, separate && header.table == "gpt");
        if (!diskmap::can_format(item, &ctx).0 && !shared && !legacy)
            || !item.mounted.is_empty()
            || item.flags.iter().any(|f| matches!(f.as_str(), "bios_grub" | "msftres" | "diag" | "hidden"))
            || (esp && !part.format && (!ctx.esp_paths.contains(&part.path) || part.cur_fs != "fat32"))
        {
            return Err(format!("{}: {}", part.path, tr(lang, "protected_partition")));
        }
        if part.format {
            continue;
        }
        if mp == "/boot" {
            if legacy && !Command::new("blkid").args(["-p", "-s", "TYPE", "-o", "value", "--", &part.path])
                .output().is_ok_and(|o| o.status.success() && o.stdout == b"ext4\n")
            {
                return Err(format!("{}: {}", part.path, tr(lang, "protected_partition")));
            }
            let (free, conflict) = diskmap::inspect_read_only(&part.path, &part.cur_fs, |root| {
                if legacy && !linux_boot_files(root) {
                    return None;
                }
                Some((diskmap::available_bytes(root)?, boot_conflict(root, plan.kernel_packages())))
            }).ok_or_else(|| format!("{}: {}", part.path, tr(lang, "boot_unverified")))?;
            if let Some(path) = conflict {
                return Err(format!("{}: /boot/{path}. {}", part.path, tr(lang, "boot_conflict")));
            }
            let need_mib = if esp || plan.kernel_packages().len() > 1 { 256 } else { 128 };
            if free < need_mib * ALIGN {
                return Err(format!("{}: {} {need_mib} MiB", part.path, tr(lang, "boot_space")));
            }
        } else if mp == "/efi" {
            if diskmap::free_bytes(&part.path).is_none_or(|free| free < diskmap::ESP_MIN_FREE) {
                return Err(format!("{}: {}", part.path, tr(lang, "esp_space")));
            }
        } else if mp == "/" {
            let clean = diskmap::inspect_read_only(&part.path, &part.cur_fs, clean_root);
            if clean != Some(true) {
                return Err(format!("{}: {}", part.path, tr(lang, "existing_root")));
            }
        }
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

pub fn create(target: &DiskInfo, start: u64, end: u64, fs: Option<&str>, lang: Lang) -> Result<String, String> {
    require_gate(target, lang)?;
    let disk = target.path.as_str();
    if end >= target.size_bytes || start > end {
        return Err(tr(lang, "disk_changed").into());
    }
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
    if !matches!(t_low.as_str(), "gpt" | "msdos" | "mbr") {
        return Err(tr(lang, "unsupported_table").into());
    }
    let want_esp = diskmap::is_fat(&fs_key) && t_low == "gpt";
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
        .find(|i| i.kind == ItemKind::Part && i.number == Some(number)
            && i.start == s && i.end == e && i.mounted.is_empty())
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
        require_gate(target, lang)?;
        if !sys::list_partitions(disk).iter().any(|p| {
            p.path == path && p.start == s && p.size == e - s + 1
        }) {
            return Err(tr(lang, "disk_changed").into());
        }
        let mut args: Vec<&str> = mkfs.to_vec();
        args.push(&path);
        run_op(&args, &format!("Создание файловой системы {fs_key}"))?;
        settle();
    }

    Ok(path)
}

pub fn mklabel(target: &DiskInfo, table: &str, whole_fs: &str, lang: Lang) -> Result<String, String> {
    require_gate(target, lang)?;
    let disk = target.path.as_str();
    if table != "gpt" && table != "msdos" {
        return Err(format!("Неизвестный тип таблицы разделов: {table}."));
    }
    let m = diskmap::read_disk(disk);
    let cur = m.disk.as_ref().filter(|d| d.path == disk && d.size == target.size_bytes)
        .map(|d| d.table.as_str()).ok_or_else(|| tr(lang, "disk_changed").to_string())?;
    let expected = if whole_fs.is_empty() { "unknown" } else { "loop" };
    let same_fs = whole_fs.is_empty() || m.items.iter()
        .any(|p| p.kind == ItemKind::Part && p.fstype == whole_fs);
    if cur != expected || !same_fs || !sys::list_partitions(disk).is_empty() {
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

pub fn delete(target: &DiskInfo, expected: &MapItem, lang: Lang) -> Result<String, String> {
    require_gate(target, lang)?;
    let disk = target.path.as_str();
    let number = expected.number.ok_or_else(|| tr(lang, "disk_changed").to_string())?;
    let (m, ctx) = fresh(disk)?;
    let item = m
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Part && i.number == Some(number))
        .ok_or_else(|| {
            format!("Раздела №{number} на диске больше нет — таблица изменилась. Обнови карту диска.")
        })?;
    if item != expected {
        return Err(tr(lang, "disk_changed").into());
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserved_boot_must_not_override_a_selected_initramfs_or_write_through_links() {
        let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-boot-XXXXXX")).unwrap();
        let bore = &["linux-cachyos-bore"];
        let both = &["linux-cachyos-bore", "linux-lts"];
        for name in ["vmlinuz-linux-lts", "initramfs-linux-lts.img", "amd-ucode.img"] {
            std::fs::write(dir.join(name), b"previous").unwrap();
        }
        assert_eq!(boot_conflict(&dir, both), None);
        for name in ["initrd.img-linux-lts", "initrd-linux-lts.gz.old", "initramfs-linux-lts-fallback.img",
                     "booster-linux-lts.img"] {
            std::fs::write(dir.join(name), b"previous").unwrap();
            assert_eq!(boot_conflict(&dir, bore), None);
            assert_eq!(boot_conflict(&dir, both).as_deref(), Some(name));
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        for name in ["grub", "vmlinuz-linux-cachyos-bore", "initramfs-linux-cachyos-bore.img"] {
            std::os::unix::fs::symlink("missing", dir.join(name)).unwrap();
            assert_eq!(boot_conflict(&dir, bore).as_deref(), Some(name));
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_root_is_detected_even_under_a_btrfs_subvolume() {
        for marker in ["etc/fstab", "usr/lib/os-release", "@/etc/fstab", "@root/var/lib/pacman/local"] {
            let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-root-XXXXXX")).unwrap();
            assert_eq!(clean_root(&dir), Some(true));
            std::fs::create_dir_all(dir.join(marker)).unwrap();
            assert_eq!(clean_root(&dir), Some(false));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn stale_esp_flag_only_allows_preserving_verified_ext4_boot() {
        let map = diskmap::parse_parted("BYT;\n/dev/vda:42949672960B:virtblk:512:512:gpt:VM:;\n\
            1:1048576B:105906175B:104857600B:fat32:Windows:boot, esp;\n\
            4:1258291200B:3221225471B:1962934272B:ext4:Boot:boot, esp;\n\
            6:3221225472B:3821010943B:599785472B:fat32:Linux:boot, esp;\n");
        let ctx = diskmap::build_context(&map, |path| (path == "/dev/vda6").then_some(false));
        let item = &map.items[1];
        assert!(!diskmap::can_format(item, &ctx).0);
        assert!(!diskmap::can_delete(item, &ctx).0);
        assert!(!diskmap::can_delete(&map.items[2], &ctx).0);
        assert_eq!(ctx.esp_count, 1);
        let mut part = ManualPart {
            path: "/dev/vda4".into(), size: item.size, start: item.start,
            cur_fs: "ext4".into(), raw_fs: "ext4".into(),
            parttype: "C12A7328-F81F-11D2-BA4B-00A0C93EC93B".into(),
            part_uuid: None, fs_uuid: None, mountpoint: Some("/boot".into()),
            format: false, fs: "ext4".into(),
        };
        assert!(legacy_boot_candidate(&part, item, true));
        assert!(!legacy_boot_candidate(&part, item, false));
        assert!(!legacy_boot_candidate(&part, &map.items[0], true));
        part.format = true;
        assert!(!legacy_boot_candidate(&part, item, true));
        part.format = false;
        part.raw_fs = "vfat".into();
        assert!(!legacy_boot_candidate(&part, item, true));
        part.raw_fs = "ext4".into();
        part.mountpoint = Some("/".into());
        assert!(!legacy_boot_candidate(&part, item, true));
    }

    #[test]
    fn old_boot_requires_grub_and_a_real_kernel_without_efi_or_root_files() {
        let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-boot-XXXXXX")).unwrap();
        let kernel = dir.join("vmlinuz-linux-lts");
        assert!(!linux_boot_files(&dir));
        std::fs::write(&kernel, b"test kernel").unwrap();
        assert!(!linux_boot_files(&dir));
        std::fs::create_dir(dir.join("grub")).unwrap();
        std::fs::write(dir.join("grub/grub.cfg"), b"test menu").unwrap();
        assert!(linux_boot_files(&dir));
        for name in ["EFI", "efi", "etc"] {
            std::fs::create_dir(dir.join(name)).unwrap();
            assert!(!linux_boot_files(&dir));
            std::fs::remove_dir(dir.join(name)).unwrap();
        }
        std::fs::remove_file(&kernel).unwrap();
        std::os::unix::fs::symlink("grub/grub.cfg", &kernel).unwrap();
        assert!(!linux_boot_files(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
