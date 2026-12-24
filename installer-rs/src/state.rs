use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskInfo {
    pub path: String,
    pub size_bytes: u64,
    pub model: String,
    pub removable: bool,
    pub sector_size: u64,
    /// DISK-SEQ меняется при повторном использовании того же /dev/sdX.
    pub sequence: u64,
}

impl DiskInfo {
    pub fn display_line(&self) -> String {
        let gib = self.size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let rm = if self.removable { "  [USB]" } else { "" };
        format!("{}  —  {:.1} GiB  {}{}", self.path, gib, self.model, rm)
            .trim_end()
            .to_string()
    }
}

#[derive(Clone, Debug)]
pub struct ManualPart {
    pub path: String,
    pub size: u64,
    pub start: u64,
    pub cur_fs: String,
    pub raw_fs: String,
    pub parttype: String,
    pub part_uuid: Option<String>,
    pub fs_uuid: Option<String>,
    pub mountpoint: Option<String>,
    pub format: bool,
    pub fs: String,
}

impl ManualPart {
    pub fn same_partition(&self, other: &Self) -> bool {
        self.path == other.path
            && self.start == other.start
            && self.size == other.size
            && self.part_uuid == other.part_uuid
            && self.fs_uuid == other.fs_uuid
            && self.parttype == other.parttype
            && self.raw_fs == other.raw_fs
            && self.cur_fs == other.cur_fs
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartMode {
    Wipe,
    Manual,
}

#[derive(Clone)]
pub struct InstallState {
    pub lang: Lang,
    pub username: String,
    pub password: String,
    pub password2: String,
    pub root_password: String,
    pub root_password2: String,
    pub hostname: String,
    pub profiles: Vec<String>,
    pub disk: Option<DiskInfo>,
    pub net_ok: bool,
    /// Ничего не выбрано заранее: регион и город пользователь выбирает сам.
    pub timezone: Option<String>,
    pub gfx: String,
    pub browser: String,
    pub editor: String,
    pub protonup: bool,
    pub repos: Vec<String>,
    pub kb_layout1: String,
    pub kb_layout2: String,
    pub kb_toggle: String,
    pub kb_desc: String,
    pub kernel: String,
    pub part_mode: PartMode,
    pub part_desc: String,
    pub fs: String,
    pub btrfs_subvols: bool,
    pub btrfs_compress: bool,
    pub separate_home: bool,
    pub root_size_gib: u32,
    pub luks: bool,
    pub luks_password: String,
    pub luks_password2: String,
    pub manual_parts: Vec<ManualPart>,
}

impl Default for InstallState {
    fn default() -> Self {
        Self {
            lang: Lang::Ru,
            username: String::new(),
            password: String::new(),
            password2: String::new(),
            root_password: String::new(),
            root_password2: String::new(),
            hostname: "ouvert".into(),
            profiles: vec!["Plume".into()],
            disk: None,
            net_ok: false,
            timezone: None,
            gfx: "All open-source".into(),
            browser: "waterfox-bin".into(),
            editor: "kate".into(),
            protonup: true,
            repos: vec!["multilib".into()],
            kb_layout1: "us".into(),
            kb_layout2: "ru".into(),
            kb_toggle: "grp:alt_shift_toggle".into(),
            kb_desc: "us, ru (Alt + Shift)".into(),
            kernel: "cachyos-bore".into(),
            part_mode: PartMode::Wipe,
            part_desc: String::new(),
            fs: "ext4".into(),
            btrfs_subvols: true,
            btrfs_compress: true,
            separate_home: false,
            root_size_gib: 40,
            luks: false,
            luks_password: String::new(),
            luks_password2: String::new(),
            manual_parts: Vec::new(),
        }
    }
}

impl InstallState {
    pub fn select_disk(&mut self, disk: Option<DiskInfo>) {
        if self.disk != disk {
            self.manual_parts.clear();
            self.part_desc.clear();
            self.disk = disk;
        }
    }

    pub fn disk_path(&self) -> Option<&str> {
        self.disk.as_ref().map(|d| d.path.as_str())
    }

    pub fn disk_desc(&self) -> Option<String> {
        self.disk.as_ref().map(DiskInfo::display_line)
    }

    /// Первый пакет задаёт основное ядро в GRUB даже при повторном использовании /boot.
    pub fn kernel_packages(&self) -> &'static [&'static str] {
        KERNEL_CHOICES.iter()
            .find(|(key, _, _)| *key == self.kernel)
            .unwrap_or(&KERNEL_CHOICES[0]).2
    }

    pub fn refresh_parts(&mut self, mut parts: Vec<ManualPart>) {
        for p in &mut parts {
            if let Some(old) = self.manual_parts.iter().find(|old| p.same_partition(old)) {
                p.mountpoint = old.mountpoint.clone();
                p.format = old.format;
                p.fs = old.fs.clone();
            }
        }
        self.manual_parts = parts;
    }

    pub fn separate_efi(&self) -> bool {
        self.part_mode == PartMode::Manual
            && self.manual_parts.iter().any(|p| p.mountpoint.as_deref() == Some("/efi"))
    }

    /// На общей ESP --removable может перезаписать чужой EFI/BOOT/BOOTX64.EFI.
    pub fn reuses_esp(&self) -> bool {
        let assigned = |mount: &str| self.manual_parts.iter()
            .find(|p| p.mountpoint.as_deref() == Some(mount));
        self.part_mode == PartMode::Manual && assigned("/efi").or_else(|| assigned("/boot"))
            .is_some_and(|p| !p.format && p.cur_fs == "fat32")
    }

    /// На внутреннем диске нужен пункт GRUB в NVRAM, даже если ESP новая.
    /// Иначе прошивка продолжит загружать Windows с первой ESP.
    pub fn grub_removable(&self) -> bool {
        !self.reuses_esp() && self.disk.as_ref().is_some_and(|d| d.removable)
    }

    pub fn has_plume(&self) -> bool {
        self.profiles.iter().any(|p| p == "Plume")
    }

    pub fn no_desktop(&self) -> bool {
        self.profiles.len() == 1 && self.profiles[0] == NO_DESKTOP_PROFILE
    }

    pub fn profile_names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        for &(disp, prof, _) in DESKTOP_ENVIRONMENTS.iter().chain(WINDOW_MANAGERS.iter()) {
            if self.profiles.iter().any(|p| p == prof) {
                names.push(disp);
            }
        }
        names
    }

    pub fn selected_greeter(&self) -> &'static str {
        for p in &self.profiles {
            if let Some(&(_, _, g)) = DESKTOP_ENVIRONMENTS
                .iter()
                .chain(WINDOW_MANAGERS.iter())
                .find(|&&(_, prof, _)| prof == p)
            {
                return g;
            }
        }
        "lightdm-gtk-greeter"
    }

    pub fn archinstall_profiles(&self) -> Vec<&str> {
        self.profiles
            .iter()
            .map(String::as_str)
            .filter(|p| *p != "Plume" && *p != NO_DESKTOP_PROFILE)
            .collect()
    }

    pub fn effective_editor(&self) -> &str {
        if self.has_plume() {
            ""
        } else {
            &self.editor
        }
    }
}

pub type SharedState = Rc<RefCell<InstallState>>;

pub const NO_DESKTOP_PROFILE: &str = "Minimal";

/// (отображаемое имя, имя профиля archinstall 4.4 или "Plume", greeter)
pub const DESKTOP_ENVIRONMENTS: &[(&str, &str, &str)] = &[
    ("Plume", "Plume", "lightdm-gtk-greeter"),
    ("Cinnamon", "Cinnamon", "lightdm-gtk-greeter"),
    ("GNOME", "GNOME", "gdm"),
    ("XFCE", "Xfce4", "lightdm-gtk-greeter"),
    ("COSMIC", "Cosmic", "cosmic-greeter"),
    ("MATE", "Mate", "lightdm-gtk-greeter"),
    ("Budgie", "Budgie", "lightdm-slick-greeter"),
    ("LXQt", "Lxqt", "sddm"),
    ("Deepin", "Deepin", "lightdm-gtk-greeter"),
    ("Enlightenment", "Enlightenment", "lightdm-gtk-greeter"),
];

pub const WINDOW_MANAGERS: &[(&str, &str, &str)] = &[
    ("Hyprland", "Hyprland", "sddm"),
    ("Niri + DankMaterialShell", "niri - DankMaterialShell", "dms-greeter"),
    ("Niri", "niri", "lightdm-gtk-greeter"),
    ("Sway", "Sway", "lightdm-gtk-greeter"),
    ("i3", "i3-wm", "lightdm-gtk-greeter"),
    ("River", "River", "lightdm-gtk-greeter"),
    ("Labwc", "Labwc", "lightdm-gtk-greeter"),
    ("Awesome", "Awesome", "lightdm-gtk-greeter"),
    ("Bspwm", "Bspwm", "lightdm-gtk-greeter"),
    ("Qtile", "Qtile", "lightdm-gtk-greeter"),
    ("Xmonad", "Xmonad", "lightdm-gtk-greeter"),
];

pub const GFX_DRIVERS: &[&str] = &[
    "All open-source",
    "AMD / ATI (open-source)",
    "Intel (open-source)",
    "Nvidia (open kernel module for newer GPUs, Turing+)",
    "Nvidia (open-source nouveau driver)",
    "VirtualBox (open-source)",
];

pub const BROWSERS: &[(&str, &str)] = &[
    ("waterfox-bin", "Waterfox"),
    ("helium-browser-bin", "Helium"),
    ("firefox", "Firefox"),
    ("chromium", "Chromium"),
    ("", "sw_none"),
];

pub const EDITORS: &[(&str, &str)] = &[
    ("kate", "Kate"),
    ("vim", "Vim"),
    ("nano", "Nano"),
    ("micro", "Micro"),
    ("", "sw_none"),
];

pub const FILESYSTEMS: &[&str] = &["ext4", "btrfs", "xfs", "f2fs"];
pub const MANUAL_FILESYSTEMS: &[&str] = &["ext4", "btrfs", "xfs", "f2fs", "fat32"];
pub const MOUNTPOINTS: &[&str] = &["/", "/boot", "/efi", "/home", "swap"];

/// Первыми идут us и ru, затем все остальные из EXTRA_KB_LAYOUTS (system.py).
pub const PRIMARY_KB_LAYOUTS: &[(&str, &str, &str)] = &[
    ("us", "Английская US (us)", "English US (us)"),
    ("ru", "Русская (ru)", "Russian (ru)"),
    ("de", "Немецкая (de)", "German (de)"),
    ("fr", "Французская (fr)", "French (fr)"),
    ("es", "Испанская (es)", "Spanish (es)"),
    ("it", "Итальянская (it)", "Italian (it)"),
    ("pl", "Польская (pl)", "Polish (pl)"),
    ("ua", "Украинская (ua)", "Ukrainian (ua)"),
    ("by", "Белорусская (by)", "Belarusian (by)"),
    ("kz", "Казахская (kz)", "Kazakh (kz)"),
    ("ee", "Эстонская (ee)", "Estonian (ee)"),
    ("fi", "Финская (fi)", "Finnish (fi)"),
    ("nl", "Нидерландская (nl)", "Dutch (nl)"),
    ("tr", "Турецкая (tr)", "Turkish (tr)"),
    ("pt", "Португальская (pt)", "Portuguese (pt)"),
    ("cz", "Чешская (cz)", "Czech (cz)"),
    ("se", "Шведская (se)", "Swedish (se)"),
    ("gb", "Английская UK (gb)", "English UK (gb)"),
];

/// (xkb_option, ru_label, en_label, gnome_fwd, gnome_back)
pub const KB_TOGGLES: &[(&str, &str, &str, &str, &str)] = &[
    ("grp:alt_shift_toggle", "Alt + Shift", "Alt + Shift", "['<Alt>Shift_L']", "['<Shift>Alt_L']"),
    ("grp:win_space_toggle", "Super + Пробел", "Super + Space", "['<Super>space']", "['<Shift><Super>space']"),
    ("grp:ctrl_shift_toggle", "Ctrl + Shift", "Ctrl + Shift", "['<Control>Shift_L']", "['<Shift>Control_L']"),
    ("grp:caps_toggle", "Caps Lock", "Caps Lock", "['Caps_Lock']", "['<Shift>Caps_Lock']"),
    ("grp:ctrl_space_toggle", "Ctrl + Пробел", "Ctrl + Space", "['<Control>space']", "['<Shift><Control>space']"),
    ("grp:alt_space_toggle", "Alt + Пробел", "Alt + Space", "['<Alt>space']", "['<Shift><Alt>space']"),
    ("grp:ctrl_alt_toggle", "Ctrl + Alt", "Ctrl + Alt", "['<Control>Alt_L']", "['<Alt>Control_L']"),
];

/// (ключ, ключ i18n, пакеты ядер)
pub const KERNEL_CHOICES: &[(&str, &str, &[&str])] = &[
    ("cachyos-bore", "kern_ouvert", &["linux-cachyos-bore"]),
    ("cachyos-bore+lts", "kern_both", &["linux-cachyos-bore", "linux-lts"]),
    ("linux", "kern_linux", &["linux"]),
    ("linux-lts", "kern_lts", &["linux-lts"]),
];

/// Пакетные системные пользователи окружений (Патч 70, Bug 70).
pub const PKG_USERS: &[&str] = &[
    "avahi",
    "colord",
    "cosmic-greeter",
    "cups",
    "dnsmasq",
    "flatpak",
    "gdm",
    "geoclue",
    "git",
    "greeter",
    "lightdm",
    "nm-openconnect",
    "nm-openvpn",
    "nvidia-persistenced",
    "polkitd",
    "rtkit",
    "saned",
    "sddm",
    "tss",
    "usbmux",
];
