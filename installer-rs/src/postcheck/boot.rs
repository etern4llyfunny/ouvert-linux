//! Проверяем результат archinstall на смонтированной цели, без загрузки модулей в Live.
use std::fs;
use std::path::Path;

use super::{KernelRelease, capture_cmd, tr_pair};
use crate::state::{InstallState, Lang, PartMode};

#[cfg(test)]
mod tests;

fn checked(cmd: &str, args: &[&str], lang: Lang) -> Result<String, String> {
    let (ok, out, err) = capture_cmd(cmd, args, lang)?;
    if !ok {
        let msg = tr_pair(lang, "Сбой проверки загрузки", "Boot check failed");
        return Err(format!("{msg}: {cmd} {}. {}", args.join(" "), err.trim()));
    }
    Ok(out)
}

#[derive(Clone, Debug)]
struct Mount {
    device: String,
    uuid: String,
    fs: String,
    root: String,
}

impl Mount {
    fn read(base: &Path, mp: &str, plan: &InstallState) -> Result<Self, String> {
        let lang = plan.lang;
        let path = base.join(mp.trim_start_matches('/'));
        let out = checked(
            "findmnt",
            &["-rn", "-M", &path.to_string_lossy(), "-o", "SOURCE,UUID,FSTYPE,FSROOT"],
            lang,
        )?;
        let fields: Vec<_> = out.split_whitespace().collect();
        let [source, uuid, fs_type, root] = fields.as_slice() else {
            return Err(tr_pair(
                lang,
                &format!("Не удалось проверить раздел {mp}."),
                &format!("Cannot verify partition {mp}."),
            ));
        };
        let device = source.split('[').next().unwrap_or_default();
        if plan.part_mode == PartMode::Manual {
            let part = plan.manual_parts.iter().find(|p| p.mountpoint.as_deref() == Some(mp));
            if !part.is_some_and(|p| {
                let expected = if p.format { &p.fs } else { &p.cur_fs };
                let expected = if expected == "fat32" { "vfat" } else { expected.as_str() };
                p.path == device && expected == *fs_type && (p.format || p.fs_uuid.as_deref() == Some(*uuid))
            }) {
                return Err(tr_pair(
                    lang,
                    &format!("На {mp} смонтирован неожиданный раздел {device} (UUID={uuid})."),
                    &format!("Unexpected partition {device} mounted on {mp} (UUID={uuid})."),
                ));
            }
        } else {
            // После автоматической разметки имена разделов ещё не были известны
            // на этапе выбора диска. Проверяем всю цепочку до физического диска.
            let parents = checked("lsblk", &["-srn", "-o", "PATH,TYPE", device], lang)?;
            let expected_fs = if mp == "/" { plan.fs.as_str() } else { "vfat" };
            let disk = plan.disk_path().unwrap_or_default();
            if *fs_type != expected_fs || !on_disk(&parents, disk, mp == "/" && plan.luks) {
                return Err(tr_pair(
                    lang,
                    &format!("Раздел {mp} ({device}, {fs_type}) не соответствует плану установки на {disk}."),
                    &format!("Partition {mp} ({device}, {fs_type}) does not match the installation plan for {disk}."),
                ));
            }
        }
        Ok(Self { device: device.into(), uuid: (*uuid).into(), fs: (*fs_type).into(), root: (*root).into() })
    }

    fn matches_fstab(&self, fstab: &str, mp: &str) -> bool {
        let mut rows = fstab
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().split_whitespace())
            .filter(|fields| fields.clone().nth(1) == Some(mp));
        let Some(row) = rows.next() else { return false };
        let fields: Vec<_> = row.collect();
        let [src, _, fs_type, options, dump, pass] = fields.as_slice() else {
            return false;
        };
        rows.next().is_none()
            && *src == format!("UUID={}", self.uuid)
            && *fs_type == self.fs
            && *dump == "0"
            && matches!(*pass, "0" | "1" | "2")
            && !options.split(',').any(|o| matches!(o, "noauto" | "nofail" | "ro") || o.starts_with("subvolid="))
            && (self.fs != "btrfs"
                || options.split(',').filter_map(|o| o.strip_prefix("subvol=")).eq([self.root.as_str()]))
    }

    fn matches_args(&self, args: &[&str]) -> bool {
        let mut subvolumes = args
            .iter()
            .filter_map(|a| a.strip_prefix("rootflags="))
            .flat_map(|options| options.split(','))
            .filter(|o| o.starts_with("subvol=") || o.starts_with("subvolid="));
        let matches = match subvolumes.next() {
            None => self.root == "/",
            Some(arg) => {
                self.fs == "btrfs"
                    && arg.strip_prefix("subvol=").is_some_and(|v| {
                        !v.is_empty() && v.trim_start_matches('/') == self.root.trim_start_matches('/')
                    })
            }
        };
        matches
            && subvolumes.next().is_none()
            && args.iter().filter_map(|s| s.strip_prefix("root=")).eq([format!("UUID={}", self.uuid)])
            && args.iter().filter_map(|s| s.strip_prefix("rootfstype=")).all(|fs| fs == self.fs)
    }
}

fn on_disk(parents: &str, disk: &str, encrypted: bool) -> bool {
    let mut lines = parents.lines();
    if encrypted && !lines.next().is_some_and(|l| l.ends_with(" crypt")) {
        return false;
    }
    lines.next().is_some_and(|l| l.ends_with(" part"))
        && lines.next() == Some(&format!("{disk} disk"))
        && lines.next().is_none()
}

fn checked_mount(base: &Path, mp: &str, plan: &InstallState, fstab: &str) -> Result<Mount, String> {
    let mount = Mount::read(base, mp, plan)?;
    if !mount.matches_fstab(fstab, mp) {
        return Err(tr_pair(
            plan.lang,
            &format!("Проверьте /etc/fstab. Для {mp} нужна одна запись UUID={} ({}).", mount.uuid, mount.fs),
            &format!("Check /etc/fstab. Expected one {mp} entry for UUID={} ({}).", mount.uuid, mount.fs),
        ));
    }
    Ok(mount)
}

// Разбираем только команды, которые генерирует 10_linux. Заголовки локализованы,
// номера подменю меняются, а строки echo и другие пункты могут называть то же ядро.
fn entry_matches(lines: &[&str], pkg: &str, root: &Mount, boot: &Mount, luks: Option<&str>) -> bool {
    let mut search = false;
    let mut linux = false;
    let mut initrd = false;
    for line in lines {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("search") if line.contains("--set=root") => {
                search = line.contains("--fs-uuid") && words.last() == Some(&boot.uuid);
            }
            Some("linux" | "linuxefi") => {
                if linux || !search || words.next() != Some(&format!("/vmlinuz-{pkg}")) {
                    return false;
                }
                let args: Vec<_> = words.collect();
                if !root.matches_args(&args) {
                    return false;
                }
                if let Some(id) = luks
                    && !args.iter().any(|&a| {
                        a == format!("cryptdevice=UUID={id}:root") || a == format!("rd.luks.name={id}=root")
                    })
                {
                    return false;
                }
                linux = true;
            }
            Some("initrd" | "initrdefi") => {
                let images: Vec<_> = words.collect();
                let Some((main, early)) = images.split_last() else { return false };
                if initrd || !linux || *main != format!("/initramfs-{pkg}.img")
                    || !early.iter().all(|&path| matches!(path,
                        "/intel-uc.img" | "/intel-ucode.img" | "/amd-uc.img" | "/amd-ucode.img"
                        | "/early_ucode.cpio" | "/microcode.cpio"))
                {
                    return false;
                }
                initrd = true;
            }
            _ => {}
        }
    }
    linux && initrd
}

fn check_menu(
    cfg: &str,
    plan: &InstallState,
    root: &Mount,
    boot: &Mount,
    luks: Option<&str>,
) -> Result<(), String> {
    let lang = plan.lang;
    let pkgs = plan.kernel_packages();
    let mut default_zero = false;
    let mut first = true;
    let mut local_linux = false;
    let mut found = vec![false; pkgs.len()];
    let mut lines = cfg.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if line == "### BEGIN /etc/grub.d/10_linux ###" {
            local_linux = true;
        } else if line == "### END /etc/grub.d/10_linux ###" {
            local_linux = false;
        }
        if let Some(value) = line.strip_prefix("set default=") {
            match value.trim_matches(['"', '\'']) {
                "0" => default_zero = true,
                "${next_entry}" if !default_zero => {}
                _ => {
                    return Err(tr_pair(
                        lang,
                        "GRUB может выбрать другое ядро по умолчанию.",
                        "GRUB may select a different default kernel.",
                    ));
                }
            }
        }
        if first && line.starts_with("submenu ") {
            break;
        }
        if !line.starts_with("menuentry ") {
            continue;
        }
        let entry: Vec<_> = lines.by_ref().take_while(|l| *l != "}").collect();
        let mut valid = false;
        for (idx, pkg) in pkgs.iter().enumerate() {
            if entry_matches(&entry, pkg, root, boot, luks) {
                found[idx] = true;
                valid = true;
            }
        }
        if first && (!default_zero || !found[0]) {
            break;
        }
        if local_linux && !valid {
            return Err(tr_pair(
                lang,
                "GRUB предлагает устаревший или неверный пункт ядра в меню Linux.",
                "GRUB contains a stale or invalid entry in the Linux menu.",
            ));
        }
        first = false;
    }
    if first {
        let pkg = pkgs[0];
        return Err(tr_pair(
            lang,
            &format!(
                "Первый пункт GRUB должен загружать {pkg} и его initramfs с выбранным корнем. Проверьте /boot/grub/grub.cfg."
            ),
            &format!(
                "The first GRUB entry must load {pkg} and its initramfs with the selected root. Check /boot/grub/grub.cfg."
            ),
        ));
    }
    if let Some(i) = found.iter().position(|ok| !ok) {
        let pkg = pkgs[i];
        return Err(tr_pair(
            lang,
            &format!("В GRUB нет рабочего пункта для {pkg}."),
            &format!("No valid GRUB entry for {pkg}."),
        ));
    }
    Ok(())
}

fn pinned_kernel(defaults: &str, primary: &str) -> bool {
    // Проверяем и настройки будущих grub-mkconfig. Совпадения по умолчанию
    // в текущем меню недостаточно, если второе ядро появится при обновлении.
    let setting = |key: &str, value: &str| {
        defaults
            .lines()
            .map(str::trim)
            .filter_map(|s| s.strip_prefix(key))
            .map(|v| v.trim_matches(['"', '\'']))
            .eq([value])
    };
    setting("GRUB_DEFAULT=", "0")
        && setting("GRUB_SAVEDEFAULT=", "false")
        && setting("GRUB_TOP_LEVEL=", &format!("/boot/vmlinuz-{primary}"))
}

// Наличие файла на ESP не гарантирует, что прошивка увидит его. Ищем активную
// запись именно нашей ESP в BootOrder. Название пункта может меняться.
fn grub_position(list: &str, partuuid: &str) -> Option<usize> {
    let list = list.to_ascii_lowercase().replace('\\', "/");
    let order = list.lines().find_map(|l| l.strip_prefix("bootorder:"))?;
    let partuuid = partuuid.trim().to_ascii_lowercase();
    let id = if gtk4::glib::uuid_string_is_valid(&partuuid) {
        format!(",gpt,{partuuid},")
    } else {
        let (disk, part) = partuuid.split_once('-')?;
        let number = u8::from_str_radix(part, 16).ok()?;
        format!("hd({number},mbr,0x{disk},")
    };
    order.trim().split(',').position(|num| {
        let key = format!("boot{}*", num.trim());
        list.lines().any(|line| {
            line.starts_with(&key)
                && line.split_once(&id).and_then(|(_, rest)| rest.split_once(")/")).is_some_and(|(_, path)| {
                    let loader = path.strip_prefix("file(").unwrap_or(path).trim_start_matches('/');
                    loader.split([')', ' ', '\t']).next() == Some("efi/grub/grubx64.efi")
                })
        })
    })
}

fn check_efi(base: &Path, plan: &InstallState, esp: &Mount, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let lang = plan.lang;
    let dir = base.join(if plan.separate_efi() { "efi/EFI" } else { "boot/EFI" });
    for (required, path) in
        [(!plan.grub_removable(), "GRUB/grubx64.efi"), (!plan.reuses_esp(), "BOOT/BOOTX64.EFI")]
    {
        if required {
            checked("grub-file", &["--is-x86_64-efi", &dir.join(path).to_string_lossy()], lang)?;
        }
    }
    if !plan.grub_removable() {
        let uuid = checked("lsblk", &["-dnro", "PARTUUID", &esp.device], lang)?;
        let order = checked("efibootmgr", &[], lang)?;
        match grub_position(&order, &uuid) {
            None => {
                return Err(tr_pair(
                    lang,
                    &format!("В порядке загрузки UEFI нет активной записи GRUB для {}.", esp.device),
                    &format!("No active GRUB entry for {} in UEFI boot order.", esp.device),
                ));
            }
            Some(0) => {}
            Some(_) => log(&tr_pair(
                lang,
                "[ouvert] Внимание! GRUB не первый в очереди загрузки UEFI. При необходимости выберите его в меню прошивки.\n",
                "[ouvert] Warning! GRUB is not first in UEFI boot order. Select it in the firmware menu if necessary.\n",
            )),
        }
    }
    Ok(())
}

// --show-depends не загружает модуль. Проверяем также зависимости и сжатые
// .ko.zst по путям из индекса цели, а не файлы текущего ядра Live.
fn check_modules(base: &Path, release: &str, name: &str, lang: Lang) -> Result<(), String> {
    let paths = checked(
        "modprobe",
        &["-C", "/dev/null", "-d", &base.to_string_lossy(), "-S", release, "--show-depends", name],
        lang,
    )?;
    let mut valid = false;
    for line in paths.lines() {
        let mut fields = line.split_whitespace();
        valid = match (fields.next(), fields.next()) {
            (Some("builtin"), Some(_)) => true,
            (Some("insmod"), Some(module)) if Path::new(module).starts_with(base) => {
                let version = checked("modinfo", &["-F", "vermagic", module], lang)?;
                version.split_whitespace().next() == Some(release)
            }
            _ => false,
        };
        if !valid {
            break;
        }
    }
    if !valid {
        return Err(tr_pair(
            lang,
            &format!("Не удалось проверить модуль {name} для {release}."),
            &format!("Could not verify module {name} for {release}."),
        ));
    }
    Ok(())
}

fn initramfs_ok(listing: &str, release: &str, encrypted: bool) -> bool {
    let mut init = false;
    let mut modules = false;
    let mut crypt = false;
    for path in listing.lines().map(|s| s.trim_start_matches("./")) {
        init |= path == "init";
        crypt |= path.ends_with("/cryptsetup");
        if let Some(sub) = path.trim_start_matches("usr/").strip_prefix("lib/modules/")
            && let Some((version, entry)) = sub.split_once('/')
        {
            if version != release {
                return false;
            }
            modules |= entry == "modules.dep.bin";
        }
    }
    init && modules && (!encrypted || crypt)
}

fn check_kernel(
    base: &Path,
    kr: &KernelRelease,
    filesystems: &[&str],
    encrypted: bool,
    lang: Lang,
) -> Result<(), String> {
    let pkg = &kr.pkgbase;
    let release = &kr.release;
    let image = base.join(format!("boot/vmlinuz-{pkg}"));
    let installed = base.join(format!("usr/lib/modules/{release}/vmlinuz"));
    checked("cmp", &["-s", &image.to_string_lossy(), &installed.to_string_lossy()], lang).map_err(|_| {
        tr_pair(
            lang,
            &format!("/boot/vmlinuz-{pkg} не совпадает с ядром {release}."),
            &format!("/boot/vmlinuz-{pkg} does not match kernel {release}."),
        )
    })?;
    let ramdisk = base.join(format!("boot/initramfs-{pkg}.img"));
    let listing = checked("lsinitcpio", &["-l", &ramdisk.to_string_lossy()], lang)?;
    if !initramfs_ok(&listing, release, encrypted) {
        return Err(tr_pair(
            lang,
            &format!("Некорректный initramfs для {pkg} ({release}). Проверьте сборку mkinitcpio."),
            &format!("Invalid initramfs for {pkg} ({release}). Check the mkinitcpio build."),
        ));
    }
    for fs in filesystems {
        check_modules(base, release, &format!("fs-{fs}"), lang)?;
        if *fs == "vfat" {
            for table in ["nls_cp437", "nls_ascii"] {
                check_modules(base, release, table, lang)?;
            }
        }
    }
    Ok(())
}

fn luks_id(root: &Mount, lang: Lang) -> Result<String, String> {
    let parents = checked("lsblk", &["-srn", "-o", "TYPE,UUID", &root.device], lang)?;
    parents
        .lines()
        .find_map(|line| line.strip_prefix("part "))
        .filter(|id| !id.is_empty())
        .map(String::from)
        .ok_or_else(|| tr_pair(lang, "Не найден UUID контейнера LUKS.", "LUKS UUID not found."))
}

pub(super) fn verify(
    base: &Path,
    plan: &InstallState,
    releases: &[KernelRelease],
    log: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let lang = plan.lang;
    let read = |path: &str| fs::read_to_string(base.join(path)).map_err(|e| format!("/{path}: {e}"));
    let fstab = read("etc/fstab")?;
    let root = checked_mount(base, "/", plan, &fstab)?;
    let boot = checked_mount(base, "/boot", plan, &fstab)?;
    let separate = plan.separate_efi();
    if !separate
        && fstab
            .lines()
            .any(|s| s.split('#').next().unwrap_or_default().split_whitespace().nth(1) == Some("/efi"))
    {
        return Err(tr_pair(lang, "Лишняя запись /efi в fstab.", "Unexpected /efi entry in fstab."));
    }
    let mut filesystems = vec![root.fs.as_str(), boot.fs.as_str()];
    if crate::sys::is_uefi() {
        let esp = if separate { checked_mount(base, "/efi", plan, &fstab)? } else { boot.clone() };
        if esp.fs != "vfat" {
            return Err(tr_pair(lang, "Раздел EFI должен быть FAT32.", "The EFI partition must be FAT32."));
        }
        filesystems.push("vfat");
        check_efi(base, plan, &esp, log)?;
    } else if !base.join("boot/grub/i386-pc/core.img").is_file() {
        return Err(tr_pair(lang, "Отсутствует образ GRUB для BIOS.", "BIOS GRUB image is missing."));
    }
    filesystems.sort_unstable();
    filesystems.dedup();
    if filesystems.contains(&"vfat") && !base.join("usr/bin/fsck.vfat").is_file() {
        return Err(tr_pair(
            lang,
            "В системе нет fsck.vfat из dosfstools.",
            "Missing fsck.vfat from dosfstools.",
        ));
    }
    let luks = if plan.part_mode == PartMode::Wipe && plan.luks { Some(luks_id(&root, lang)?) } else { None };
    let primary = plan.kernel_packages()[0];
    if !pinned_kernel(&read("etc/default/grub")?, primary) {
        return Err(tr_pair(
            lang,
            &format!("В /etc/default/grub не закреплено ядро {primary}."),
            &format!("The kernel {primary} is not pinned in /etc/default/grub."),
        ));
    }
    let cfg = base.join("boot/grub/grub.cfg");
    checked("grub-script-check", &[&cfg.to_string_lossy()], lang)?;
    let env = base.join("boot/grub/grubenv");
    let vars = checked("grub-editenv", &[&env.to_string_lossy(), "list"], lang)?;
    if vars.lines().any(|v| v.strip_prefix("next_entry=").is_some_and(|s| !s.is_empty())) {
        return Err(tr_pair(
            lang,
            "В grubenv осталась запись next_entry.",
            "A stale next_entry remains in grubenv.",
        ));
    }
    check_menu(&read("boot/grub/grub.cfg")?, plan, &root, &boot, luks.as_deref())?;
    for kr in releases {
        check_kernel(base, kr, &filesystems, luks.is_some(), lang)?;
    }
    log(&tr_pair(
        lang,
        &format!("[ouvert] GRUB загрузит {primary}, корень UUID={}.\n", root.uuid),
        &format!("[ouvert] GRUB selects {primary}, root UUID={}.\n", root.uuid),
    ));
    Ok(())
}
