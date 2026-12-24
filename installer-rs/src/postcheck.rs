use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use crate::config_gen;
use crate::state::{InstallState, Lang};

mod boot;

fn tr_pair(lang: Lang, ru: &str, en: &str) -> String {
    match lang {
        Lang::Ru => ru.to_string(),
        Lang::En => en.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelRelease {
    pub pkgbase: String,
    pub release: String,
}

pub fn has_server_entries(path: &Path) -> bool {
    let Ok(txt) = fs::read_to_string(path) else {
        return false;
    };
    txt.lines().any(|line| {
        let t = line.trim();
        t.strip_prefix("Server =")
            .is_some_and(|rest| !rest.trim().is_empty())
    })
}

/// Проверяет, что `[cachyos]` идёт раньше `[core]`, если обе секции есть.
/// Иначе `pacstrap` из Live ISO (CachyOS pacman) поставит обычный Arch pacman,
/// который начнёт сыпать `unknown key '%INSTALLED_DB%'`.
pub fn repo_order_ok(pacman_conf: &str, lang: Lang) -> Result<(), String> {
    let mut repos: Vec<String> = Vec::new();
    for raw in pacman_conf.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = inner.trim();
            if !name.is_empty() && name != "options" {
                repos.push(name.to_string());
            }
        }
    }
    let cachy_pos = repos.iter().position(|r| r == "cachyos");
    let core_pos = repos.iter().position(|r| r == "core");
    if let (Some(c), Some(k)) = (cachy_pos, core_pos) {
        if c > k {
            let order = repos.join(", ");
            return Err(tr_pair(
                lang,
                &format!("В /etc/pacman.conf репозиторий [core] стоит выше [cachyos] (порядок: {order})."),
                &format!("In /etc/pacman.conf, [core] appears before [cachyos] (order: {order})."),
            ));
        }
    }
    Ok(())
}

/// Ищет фактические `release` ядер в `<modules_dir>/<release>/pkgbase`
/// (не использует `uname -r` Live ISO).
pub fn find_target_kernel_releases(
    modules_dir: &Path,
    expected_kernels: &[&str],
    lang: Lang,
) -> Result<Vec<KernelRelease>, String> {
    let rd = fs::read_dir(modules_dir).map_err(|e| {
        tr_pair(
            lang,
            &format!("Не удалось прочитать {}: {e}", modules_dir.display()),
            &format!("Failed to read {}: {e}", modules_dir.display()),
        )
    })?;
    let mut found: Vec<KernelRelease> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(pkgbase_raw) = fs::read_to_string(path.join("pkgbase")) else {
            continue;
        };
        let pkgbase = pkgbase_raw.trim().to_string();
        if pkgbase.is_empty() {
            continue;
        }
        if let Some(rel) = entry.file_name().to_str() {
            found.push(KernelRelease {
                pkgbase,
                release: rel.to_string(),
            });
        }
    }
    found.sort_by(|a, b| a.release.cmp(&b.release));

    let mut out = Vec::new();
    for &expected in expected_kernels {
        let matches: Vec<&KernelRelease> =
            found.iter().filter(|k| k.pkgbase == expected).collect();
        match matches.as_slice() {
            [] => {
                return Err(tr_pair(
                    lang,
                    &format!("В {} не найден release для ядра {expected}.", modules_dir.display()),
                    &format!("No release found in {} for kernel {expected}.", modules_dir.display()),
                ));
            }
            [one] => out.push((*one).clone()),
            many => {
                let list = many
                    .iter()
                    .map(|m| m.release.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(tr_pair(
                    lang,
                    &format!("Для ядра {expected} найдено несколько каталогов modules: {list}."),
                    &format!("Multiple module directories found for kernel {expected}: {list}."),
                ));
            }
        }
    }
    Ok(out)
}

pub fn verify_boot_images(boot_dir: &Path, pkgbase: &str, lang: Lang) -> Result<(), String> {
    for fname in [
        format!("vmlinuz-{pkgbase}"),
        format!("initramfs-{pkgbase}.img"),
    ] {
        let p = boot_dir.join(&fname);
        let meta = fs::metadata(&p).map_err(|_| {
            tr_pair(
                lang,
                &format!("Отсутствует загрузочный файл: {}", p.display()),
                &format!("Missing boot file: {}", p.display()),
            )
        })?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(tr_pair(
                lang,
                &format!("Пустой или некорректный загрузочный файл: {}", p.display()),
                &format!("Empty or invalid boot file: {}", p.display()),
            ));
        }
    }
    Ok(())
}

pub fn parse_pacman_q(stdout: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in stdout.lines() {
        let mut it = line.split_whitespace();
        if let (Some(pkg), Some(ver)) = (it.next(), it.next()) {
            map.insert(pkg.to_string(), ver.to_string());
        }
    }
    map
}

pub fn strip_epoch_and_pkgrel(ver: &str) -> &str {
    let v = ver.trim();
    let no_epoch = match v.split_once(':') {
        Some((ep, rest)) if !ep.is_empty() && ep.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => v,
    };
    match no_epoch.rsplit_once('-') {
        Some((pkgver, _pkgrel)) if !pkgver.is_empty() => pkgver,
        _ => no_epoch,
    }
}

pub fn verify_headers_match(
    kernel_pkg: &str,
    kernel_ver: &str,
    headers_ver: &str,
    release: &str,
    kernel_release_file_content: &str,
    lang: Lang,
) -> Result<(), String> {
    if kernel_ver != headers_ver {
        return Err(tr_pair(
            lang,
            &format!("Рассинхрон версий {kernel_pkg}={kernel_ver} и {kernel_pkg}-headers={headers_ver}."),
            &format!("Version mismatch: {kernel_pkg}={kernel_ver} vs {kernel_pkg}-headers={headers_ver}."),
        ));
    }
    let got = kernel_release_file_content.trim();
    if got != release {
        return Err(tr_pair(
            lang,
            &format!("Дерево заголовков для {release} указывает kernel.release='{got}'."),
            &format!("Headers tree for {release} reports kernel.release='{got}'."),
        ));
    }
    Ok(())
}

/// Проверяет вывод `dkms status`, возвращает версию установленного модуля NVIDIA для `release`.
pub fn dkms_has_installed_nvidia(dkms_out: &str, release: &str) -> Option<String> {
    for raw in dkms_out.lines() {
        let line = raw.trim();
        let Some((left, right)) = line.split_once(':') else {
            continue;
        };
        let status = right.trim();
        let is_installed = status == "installed"
            || status
                .strip_prefix("installed")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('('));
        if !is_installed {
            continue;
        }
        let parts: Vec<&str> = left.split(',').map(str::trim).collect();
        if parts.len() < 2 {
            continue;
        }
        let mod_spec = parts[0];
        let rel = parts[1];
        if rel != release {
            continue;
        }
        let ver = mod_spec
            .strip_prefix("nvidia/")
            .or_else(|| mod_spec.strip_prefix("nvidia-open/"));
        if let Some(v) = ver {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn verify_modinfo(
    vermagic: &str,
    mod_version: &str,
    release: &str,
    nvidia_utils_ver: &str,
    lang: Lang,
) -> Result<(), String> {
    let vm_rel = vermagic.split_whitespace().next().unwrap_or("");
    if vm_rel != release {
        return Err(tr_pair(
            lang,
            &format!("Несовпадение vermagic для nvidia: ожидалось {release}, получено '{vm_rel}'."),
            &format!("nvidia vermagic mismatch: expected {release}, got '{vm_rel}'."),
        ));
    }
    let expected = strip_epoch_and_pkgrel(nvidia_utils_ver);
    let actual = mod_version.trim();
    if actual != expected {
        return Err(tr_pair(
            lang,
            &format!("Версия модуля nvidia ({actual}) не совпадает с nvidia-utils ({expected})."),
            &format!("nvidia module version ({actual}) does not match nvidia-utils ({expected})."),
        ));
    }
    Ok(())
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let p = dir.join(bin);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub fn run_streaming(
    cmd: &str,
    args: &[&str],
    lang: Lang,
    log_cb: &mut dyn FnMut(&str),
) -> Result<i32, String> {
    let mut child = Command::new(cmd)
        .args(args)
        .env("TERM", "dumb")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            tr_pair(
                lang,
                &format!("Не удалось запустить {cmd}: {e}"),
                &format!("Failed to start {cmd}: {e}"),
            )
        })?;

    let (tx, rx) = mpsc::channel::<String>();
    let mut handles = Vec::new();
    if let Some(mut out) = child.stdout.take() {
        let tx_c = tx.clone();
        handles.push(thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = tx_c.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
        }));
    }
    if let Some(mut err) = child.stderr.take() {
        let tx_c = tx.clone();
        handles.push(thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = tx_c.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
        }));
    }
    drop(tx);

    for chunk in rx {
        log_cb(&chunk);
    }
    for h in handles {
        let _ = h.join();
    }
    let st = child.wait().map_err(|e| {
        tr_pair(
            lang,
            &format!("Ошибка ожидания {cmd}: {e}"),
            &format!("Failed waiting for {cmd}: {e}"),
        )
    })?;
    Ok(st.code().unwrap_or(-1))
}

fn capture_cmd(cmd: &str, args: &[&str], lang: Lang) -> Result<(bool, String, String), String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| {
        tr_pair(
            lang,
            &format!("Не удалось запустить {cmd}: {e}"),
            &format!("Failed to start {cmd}: {e}"),
        )
    })?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

pub fn is_mounted(mountpoint: &str) -> bool {
    fs::read_to_string("/proc/mounts").is_ok_and(|m| {
        m.lines()
            .any(|l| l.split_whitespace().nth(1) == Some(mountpoint))
    })
}

/// Перед `archinstall` обновляет списки зеркал Arch и CachyOS через `cachyos-rate-mirrors`.
/// Возвращает `true`, если обе группы зеркал успешно обновлены и не пусты.
pub fn rank_mirrors_before_install(lang: Lang, log_cb: &mut dyn FnMut(&str)) -> bool {
    if !Path::new("/run/archiso").exists() {
        return false;
    }
    if unsafe { libc::geteuid() } != 0 {
        return false;
    }
    if find_in_path("cachyos-rate-mirrors").is_none() {
        log_cb(&tr_pair(
            lang,
            "[ouvert] cachyos-rate-mirrors не найден — используются текущие списки зеркал.\n",
            "[ouvert] cachyos-rate-mirrors not found — using existing mirrorlists.\n",
        ));
        return false;
    }
    log_cb(&tr_pair(
        lang,
        "[ouvert] Подбор свежих зеркал Arch и CachyOS (cachyos-rate-mirrors)...\n",
        "[ouvert] Ranking Arch and CachyOS mirrors (cachyos-rate-mirrors)...\n",
    ));
    let res = run_streaming(
        "timeout",
        &["-k", "10s", "180s", "cachyos-rate-mirrors"],
        lang,
        log_cb,
    );
    match res {
        Ok(0)
            if has_server_entries(Path::new("/etc/pacman.d/cachyos-mirrorlist"))
                && has_server_entries(Path::new("/etc/pacman.d/mirrorlist")) =>
        {
            log_cb(&tr_pair(
                lang,
                "[ouvert] Зеркала Arch и CachyOS обновлены.\n",
                "[ouvert] Arch and CachyOS mirrors updated.\n",
            ));
            true
        }
        Ok(code) => {
            log_cb(&tr_pair(
                lang,
                &format!("[ouvert] ПРЕДУПРЕЖДЕНИЕ: cachyos-rate-mirrors завершился с кодом {code}; продолжаем с текущими зеркалами.\n"),
                &format!("[ouvert] WARNING: cachyos-rate-mirrors exited with code {code}; continuing with existing mirrors.\n"),
            ));
            false
        }
        Err(e) => {
            log_cb(&tr_pair(
                lang,
                &format!("[ouvert] ПРЕДУПРЕЖДЕНИЕ: {e}; продолжаем с текущими зеркалами.\n"),
                &format!("[ouvert] WARNING: {e}; continuing with existing mirrors.\n"),
            ));
            false
        }
    }
}

pub fn copy_ranked_mirrorlists(
    live_dir: &Path,
    target_dir: &Path,
    lang: Lang,
    log_cb: &mut dyn FnMut(&str),
) {
    if fs::create_dir_all(target_dir).is_err() {
        return;
    }
    for name in [
        "mirrorlist",
        "cachyos-mirrorlist",
        "cachyos-v3-mirrorlist",
        "cachyos-v4-mirrorlist",
    ] {
        let src = live_dir.join(name);
        if has_server_entries(&src) {
            let dst = target_dir.join(name);
            if let Err(e) = fs::copy(&src, &dst) {
                log_cb(&tr_pair(
                    lang,
                    &format!(
                        "[ouvert] ПРЕДУПРЕЖДЕНИЕ: не удалось скопировать {}: {e}\n",
                        dst.display()
                    ),
                    &format!(
                        "[ouvert] WARNING: failed to copy {}: {e}\n",
                        dst.display()
                    ),
                ));
            }
        }
    }
}

/// Итоговая проверка установленной системы в `target_root` (после выхода `archinstall`).
pub fn verify_installation(
    target_root: &Path,
    plan: &InstallState,
    mirrors_ranked: bool,
    log_cb: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let lang = plan.lang;
    let kernels = plan.kernel_packages();
    let plume = plan.has_plume();
    let target_s = target_root.to_string_lossy().into_owned();
    if !is_mounted(&target_s) {
        return Err(tr_pair(
            lang,
            &format!("Целевой корень {target_s} не смонтирован."),
            &format!("Target root {target_s} is not mounted."),
        ));
    }

    if mirrors_ranked {
        log_cb(&tr_pair(
            lang,
            "[ouvert] Перенос отранжированных списков зеркал в целевую систему...\n",
            "[ouvert] Copying ranked mirrorlists to the target system...\n",
        ));
        copy_ranked_mirrorlists(
            Path::new("/etc/pacman.d"),
            &target_root.join("etc/pacman.d"),
            lang,
            log_cb,
        );
    }

    log_cb(&tr_pair(
        lang,
        "[ouvert] Проверка порядка репозиториев в /etc/pacman.conf цели...\n",
        "[ouvert] Checking repository order in target /etc/pacman.conf...\n",
    ));
    let pacman_conf_path = target_root.join("etc/pacman.conf");
    let pacman_conf = fs::read_to_string(&pacman_conf_path).map_err(|e| {
        tr_pair(
            lang,
            &format!("Не удалось прочитать {}: {e}", pacman_conf_path.display()),
            &format!("Failed to read {}: {e}", pacman_conf_path.display()),
        )
    })?;
    repo_order_ok(&pacman_conf, lang)?;
    crate::repositories::verify(&pacman_conf, plume, lang)?;
    if plume {
        let db = target_root.join("var/lib/pacman");
        let (ok, _, _) = capture_cmd("pacman", &["--dbpath", &db.to_string_lossy(), "-Q", "plume"], lang)?;
        if !ok || !target_root.join("usr/bin/plume-session").is_file()
            || !target_root.join("usr/share/wayland-sessions/plume.desktop").is_file()
        {
            return Err(tr_pair(
                lang,
                "Не найден установленный пакет Plume или его сеанс Wayland.",
                "The installed Plume package or its Wayland session is missing.",
            ));
        }
    }

    let releases = find_target_kernel_releases(&target_root.join("usr/lib/modules"), kernels, lang)?;
    for kr in &releases {
        log_cb(&tr_pair(
            lang,
            &format!("[ouvert] Проверка ядра {} ({})...\n", kr.pkgbase, kr.release),
            &format!("[ouvert] Checking kernel {} ({})...\n", kr.pkgbase, kr.release),
        ));
        verify_boot_images(&target_root.join("boot"), &kr.pkgbase, lang)?;
    }

    if !plan.no_desktop() && plan.gfx == config_gen::NVIDIA_OPEN_GFX {
        // Соответствует логике archinstall (profiles_handler.py):
        // для ядер с дефисом (linux-cachyos-bore, linux-lts) ставится nvidia-open-dkms,
        // для ванильного `linux` — готовый nvidia-open.
        let needs_dkms = kernels.iter().any(|k| k.contains('-'));
        let dbpath = target_root.join("var/lib/pacman");
        let dbpath_s = dbpath.to_string_lossy().into_owned();
        let mut q_args = vec!["--dbpath", dbpath_s.as_str(), "-Q"];
        let mut pkg_names: Vec<String> = Vec::new();
        for kr in &releases {
            pkg_names.push(kr.pkgbase.clone());
            if needs_dkms {
                pkg_names.push(format!("{}-headers", kr.pkgbase));
            }
        }
        pkg_names.push("nvidia-utils".into());
        for p in &pkg_names {
            q_args.push(p.as_str());
        }
        let (q_ok, q_out, q_err) = capture_cmd("pacman", &q_args, lang)?;
        if !q_ok {
            let err_s = q_err.trim();
            return Err(tr_pair(
                lang,
                &format!("Не установлены обязательные пакеты NVIDIA/ядра: {err_s}"),
                &format!("Required NVIDIA/kernel packages are missing: {err_s}"),
            ));
        }
        let vers = parse_pacman_q(&q_out);
        let nv_utils_ver = vers.get("nvidia-utils").ok_or_else(|| {
            tr_pair(
                lang,
                "В базе цели не найден пакет nvidia-utils.",
                "Package nvidia-utils not found in target database.",
            )
        })?;

        let mut need_mkinitcpio = false;
        for kr in &releases {
            if needs_dkms {
                let kver = vers.get(&kr.pkgbase).ok_or_else(|| {
                    tr_pair(
                        lang,
                        &format!("В базе цели не найден пакет {}.", kr.pkgbase),
                        &format!("Package {} not found in target database.", kr.pkgbase),
                    )
                })?;
                let hpkg = format!("{}-headers", kr.pkgbase);
                let hver = vers.get(&hpkg).ok_or_else(|| {
                    tr_pair(
                        lang,
                        &format!("В базе цели не найден пакет {hpkg}."),
                        &format!("Package {hpkg} not found in target database."),
                    )
                })?;
                let rel_file = format!("/usr/lib/modules/{}/build/include/config/kernel.release", kr.release);
                let (cat_ok, cat_out, cat_err) =
                    capture_cmd("arch-chroot", &[&target_s, "cat", &rel_file], lang)?;
                if !cat_ok {
                    let err_s = cat_err.trim();
                    return Err(tr_pair(
                        lang,
                        &format!("Не найден каталог заголовков {rel_file}: {err_s}"),
                        &format!("Headers directory not found at {rel_file}: {err_s}"),
                    ));
                }
                verify_headers_match(&kr.pkgbase, kver, hver, &kr.release, &cat_out, lang)?;

                let (dk_ok, dk_out, dk_err) =
                    capture_cmd("arch-chroot", &[&target_s, "dkms", "status"], lang)?;
                if !dk_ok || dkms_has_installed_nvidia(&dk_out, &kr.release).is_none() {
                    log_cb(&tr_pair(
                        lang,
                        &format!(
                            "[ouvert] Модуль DKMS nvidia не найден для {} — повторная сборка dkms autoinstall...\n",
                            kr.release
                        ),
                        &format!(
                            "[ouvert] DKMS nvidia module missing for {} — running dkms autoinstall...\n",
                            kr.release
                        ),
                    ));
                    if !dk_err.trim().is_empty() {
                        log_cb(&format!("{}\n", dk_err.trim()));
                    }
                    let rc = run_streaming(
                        "arch-chroot",
                        &[&target_s, "dkms", "autoinstall", "-k", &kr.release],
                        lang,
                        log_cb,
                    )?;
                    if rc != 0 {
                        return Err(tr_pair(
                            lang,
                            &format!("dkms autoinstall -k {} завершился с кодом {rc}.", kr.release),
                            &format!("dkms autoinstall -k {} exited with code {rc}.", kr.release),
                        ));
                    }
                    let (dk2_ok, dk2_out, _) =
                        capture_cmd("arch-chroot", &[&target_s, "dkms", "status"], lang)?;
                    if !dk2_ok || dkms_has_installed_nvidia(&dk2_out, &kr.release).is_none() {
                        return Err(tr_pair(
                            lang,
                            &format!(
                                "После dkms autoinstall модуль nvidia всё ещё отсутствует для {}.",
                                kr.release
                            ),
                            &format!(
                                "nvidia module is still missing for {} after dkms autoinstall.",
                                kr.release
                            ),
                        ));
                    }
                    need_mkinitcpio = true;
                }
            }

            let (vm_ok, vm_out, vm_err) = capture_cmd(
                "arch-chroot",
                &[&target_s, "modinfo", "-k", &kr.release, "-F", "vermagic", "nvidia"],
                lang,
            )?;
            if !vm_ok {
                let err_s = vm_err.trim();
                return Err(tr_pair(
                    lang,
                    &format!("Модуль nvidia отсутствует для {}: {err_s}", kr.release),
                    &format!("nvidia module missing for {}: {err_s}", kr.release),
                ));
            }
            let (mv_ok, mv_out, mv_err) = capture_cmd(
                "arch-chroot",
                &[&target_s, "modinfo", "-k", &kr.release, "-F", "version", "nvidia"],
                lang,
            )?;
            if !mv_ok {
                let err_s = mv_err.trim();
                return Err(tr_pair(
                    lang,
                    &format!("Не удалось прочитать версию модуля nvidia для {}: {err_s}", kr.release),
                    &format!("Failed to read nvidia module version for {}: {err_s}", kr.release),
                ));
            }
            verify_modinfo(&vm_out, &mv_out, &kr.release, nv_utils_ver, lang)?;

            let (drm_ok, drm_out, drm_err) = capture_cmd(
                "arch-chroot",
                &[&target_s, "modinfo", "-k", &kr.release, "-F", "vermagic", "nvidia_drm"],
                lang,
            )?;
            if !drm_ok || drm_out.split_whitespace().next() != Some(kr.release.as_str()) {
                let err_s = drm_err.trim();
                return Err(tr_pair(
                    lang,
                    &format!("Модуль nvidia_drm отсутствует или не совпадает с {}: {err_s}", kr.release),
                    &format!("nvidia_drm module is missing or does not match {}: {err_s}", kr.release),
                ));
            }
            log_cb(&tr_pair(
                lang,
                &format!(
                    "[ouvert] NVIDIA OK для {} (модуль {}, nvidia-utils {}).\n",
                    kr.release,
                    mv_out.trim(),
                    nv_utils_ver
                ),
                &format!(
                    "[ouvert] NVIDIA OK for {} (module {}, nvidia-utils {}).\n",
                    kr.release,
                    mv_out.trim(),
                    nv_utils_ver
                ),
            ));
        }

        if need_mkinitcpio {
            log_cb(&tr_pair(
                lang,
                "[ouvert] Пересборка initramfs (mkinitcpio -P)...\n",
                "[ouvert] Rebuilding initramfs (mkinitcpio -P)...\n",
            ));
            let rc = run_streaming("arch-chroot", &[&target_s, "mkinitcpio", "-P"], lang, log_cb)?;
            if rc != 0 {
                return Err(tr_pair(
                    lang,
                    &format!("mkinitcpio -P завершился с кодом {rc}."),
                    &format!("mkinitcpio -P exited with code {rc}."),
                ));
            }
        }
    }

    log_cb(&tr_pair(
        lang,
        "[ouvert] Проверка fstab, модулей, initramfs и первого пункта GRUB...\n",
        "[ouvert] Checking fstab, modules, initramfs and the first GRUB entry...\n",
    ));
    boot::verify(target_root, plan, &releases, log_cb)?;

    log_cb(&tr_pair(
        lang,
        "[ouvert] Итоговая проверка завершена успешно.\n",
        "[ouvert] Final verification completed successfully.\n",
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmpdir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ouvert-postcheck-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn repo_order_detects_cachyos_after_core() {
        let bad = "[options]\nHoldPkg = pacman\n[core]\nInclude = /x\n[extra]\nInclude = /x\n[cachyos]\nInclude = /y\n";
        assert!(repo_order_ok(bad, Lang::Ru).is_err());
        let en_err = repo_order_ok(bad, Lang::En).unwrap_err();
        assert!(en_err.is_ascii(), "expected ASCII English error, got: {en_err}");
        let good = "[options]\n[cachyos]\nInclude = /y\n[core]\nInclude = /x\n[extra]\nInclude = /x\n";
        assert!(repo_order_ok(good, Lang::Ru).is_ok());
        let arch_only = "[core]\nInclude = /x\n[extra]\nInclude = /x\n";
        assert!(repo_order_ok(arch_only, Lang::Ru).is_ok());
    }

    #[test]
    fn kernel_release_and_headers_checks() {
        let d = tmpdir("kern");
        let rel_dir = d.join("7.3.9-1-cachyos-bore");
        fs::create_dir_all(&rel_dir).unwrap();
        fs::write(rel_dir.join("pkgbase"), "linux-cachyos-bore\n").unwrap();
        // Посторонний каталог без pkgbase игнорируется
        fs::create_dir_all(d.join("7.3.1-1-cachyos-bore")).unwrap();

        let got = find_target_kernel_releases(&d, &["linux-cachyos-bore"], Lang::Ru).unwrap();
        assert_eq!(
            got,
            vec![KernelRelease {
                pkgbase: "linux-cachyos-bore".into(),
                release: "7.3.9-1-cachyos-bore".into(),
            }]
        );
        let en_err = find_target_kernel_releases(&d, &["linux-lts"], Lang::En).unwrap_err();
        assert!(en_err.is_ascii(), "expected ASCII English error, got: {en_err}");

        assert!(verify_headers_match(
            "linux-cachyos-bore",
            "7.3.9-1",
            "7.3.1-1",
            "7.3.9-1-cachyos-bore",
            "7.3.9-1-cachyos-bore\n",
            Lang::Ru
        )
        .is_err());
        assert!(verify_headers_match(
            "linux-cachyos-bore",
            "7.3.9-1",
            "7.3.9-1",
            "7.3.9-1-cachyos-bore",
            "7.3.1-1-cachyos-bore\n",
            Lang::Ru
        )
        .is_err());
        assert!(verify_headers_match(
            "linux-cachyos-bore",
            "7.3.9-1",
            "7.3.9-1",
            "7.3.9-1-cachyos-bore",
            "7.3.9-1-cachyos-bore\n",
            Lang::Ru
        )
        .is_ok());

        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn dkms_and_modinfo_checks() {
        let out = "nvidia/620.85.02, 7.3.9-1-cachyos-bore, x86_64: installed\n";
        assert_eq!(
            dkms_has_installed_nvidia(out, "7.3.9-1-cachyos-bore"),
            Some("620.85.02".into())
        );
        assert_eq!(dkms_has_installed_nvidia(out, "7.3.9-10-cachyos-bore"), None);
        assert_eq!(
            dkms_has_installed_nvidia("nvidia/620.85.02, 7.3.9-1-cachyos-bore, x86_64: built\n", "7.3.9-1-cachyos-bore"),
            None
        );

        assert_eq!(strip_epoch_and_pkgrel("1:620.85.02-2"), "620.85.02");
        assert!(verify_modinfo(
            "7.3.9-1-cachyos-bore SMP preempt mod_unload",
            "620.85.02",
            "7.3.9-1-cachyos-bore",
            "620.85.02-1",
            Lang::Ru
        )
        .is_ok());
        assert!(verify_modinfo(
            "7.3.1-1-cachyos-bore SMP preempt",
            "620.85.02",
            "7.3.9-1-cachyos-bore",
            "620.85.02-1",
            Lang::Ru
        )
        .is_err());
        let en_err = verify_modinfo(
            "7.3.9-1-cachyos-bore SMP preempt",
            "620.80.00",
            "7.3.9-1-cachyos-bore",
            "620.85.02-1",
            Lang::En
        )
        .unwrap_err();
        assert!(en_err.is_ascii(), "expected ASCII English error, got: {en_err}");
    }

    #[test]
    fn mirrorlist_and_boot_image_checks() {
        let d = tmpdir("ml");
        let empty = d.join("empty");
        fs::write(&empty, "# Server = https://example.com\n").unwrap();
        assert!(!has_server_entries(&empty));
        let valid = d.join("valid");
        fs::write(&valid, "Server = https://example.com/repo/$arch\n").unwrap();
        assert!(has_server_entries(&valid));

        fs::write(d.join("vmlinuz-linux-cachyos-bore"), b"kernel").unwrap();
        assert!(verify_boot_images(&d, "linux-cachyos-bore", Lang::Ru).is_err());
        let en_err = verify_boot_images(&d, "linux-cachyos-bore", Lang::En).unwrap_err();
        assert!(en_err.is_ascii(), "expected ASCII English error, got: {en_err}");
        fs::write(d.join("initramfs-linux-cachyos-bore.img"), b"initrd").unwrap();
        assert!(verify_boot_images(&d, "linux-cachyos-bore", Lang::Ru).is_ok());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn pacman_q_parser_works() {
        let m = parse_pacman_q("linux-cachyos-bore 7.3.9-1\nlinux-cachyos-bore-headers 7.3.1-1\n");
        assert_eq!(m.get("linux-cachyos-bore").map(String::as_str), Some("7.3.9-1"));
        assert_eq!(
            m.get("linux-cachyos-bore-headers").map(String::as_str),
            Some("7.3.1-1")
        );
    }
}
