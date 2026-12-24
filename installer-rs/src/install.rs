//! Жизненный цикл одной подтверждённой установки, независимо от GTK.
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::config_gen::ConfigFiles;
use crate::i18n::tr;
use crate::state::{InstallState, KERNEL_CHOICES};
use crate::{postcheck, sys};

pub struct Installation {
    pub log_path: PathBuf,
    log: File,
    plan: InstallState,
}

impl Installation {
    pub fn prepare(plan: InstallState) -> Result<Self, String> {
        if !sys::is_live_root() {
            return Err(tr(plan.lang, "not_live").into());
        }
        crate::partops::verify_target(&plan)?;
        let dir = gtk4::glib::mkdtemp("/run/ouvert-XXXXXX")
            .ok_or_else(|| tr(plan.lang, "log_failed").to_string())?;
        let log_path = dir.join("install.log");
        let log = new_log(&log_path).map_err(|e| format!("{} {e}", tr(plan.lang, "log_failed")))?;
        Ok(Self { log_path, log, plan })
    }

    pub fn run(
        self,
        stage: impl Fn(&'static str),
        chunk: impl Fn(&str),
    ) -> Result<(), String> {
        let Self { plan, mut log, log_path } = self;
        let lang = plan.lang;
        let mut emit = |text: &str| {
            let _ = log.write_all(text.as_bytes());
            chunk(text);
        };
        stage("stage_mirrors");
        let ranked = postcheck::rank_mirrors_before_install(lang, &mut emit);
        stage("stage_prepare");
        let files = ConfigFiles::new(&plan, Path::new("/run")).map_err(|e| e.to_string())?;
        let [config, creds] = files.paths();
        // Подбор зеркал может занять несколько минут, диск могли отключить.
        crate::partops::verify_target(&plan)?;
        let result = postcheck::run_streaming(
            "archinstall",
            &["--config", &config.to_string_lossy(), "--creds", &creds.to_string_lossy(), "--silent"],
            lang,
            &mut emit,
        );
        drop(files);
        let code = result?;
        let result = if code != 0 {
            Err(format!("archinstall ({} {code})", tr(lang, "exit_code")))
        } else {
            stage("stage_verify");
            let kernels: Vec<String> = KERNEL_CHOICES
                .iter()
                .find(|(k, _, _)| *k == plan.kernel)
                .map(|(_, _, pkgs)| pkgs.iter().map(|p| (*p).into()).collect())
                .unwrap_or_else(|| vec!["linux-cachyos-bore".into()]);
            postcheck::verify_installation(
                Path::new("/mnt"), &kernels, &plan.gfx, plan.has_plume(), ranked, lang, &mut emit,
            )
            .map_err(|e| format!("{}\n{e}", tr(lang, "progress_fail_verify")))
        };
        if result.is_ok()
            && let Err(e) = crate::wifi::transfer(
                Path::new("/var/lib/iwd"),
                Path::new("/mnt/etc/NetworkManager/system-connections"),
            )
        {
            emit(&format!("[ouvert] {} {e}\n", tr(lang, "wifi_transfer_failed")));
        }
        if let Err(e) = &result {
            crate::diskmap::remember_failed_mounts();
            emit(&format!("\n[ouvert] {e}\n"));
        }
        if postcheck::is_mounted("/mnt")
            && let Err(e) = persist_log(&log_path, Path::new("/mnt/var/log"))
        {
            emit(&format!("\n[ouvert] /var/log/ouvert-install.log: {e}\n"));
        }
        result
    }
}

fn new_log(path: &Path) -> io::Result<File> {
    File::options().write(true).create_new(true).mode(0o600).open(path)
}

fn persist_log(src: &Path, dir: &Path) -> io::Result<()> {
    if fs::canonicalize(dir)? != dir {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut dst = new_log(&dir.join("ouvert-install.log"))?;
    io::copy(&mut File::open(src)?, &mut dst)?;
    dst.sync_all()
}
