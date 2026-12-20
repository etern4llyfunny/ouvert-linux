use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    #[allow(dead_code)]
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiskInfo {
    pub path: String,
    pub size_bytes: u64,
    pub model: String,
    pub removable: bool,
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

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ManualPart {
    pub path: String,
    pub size: u64,
    pub start: u64,
    pub cur_fs: String,
    pub raw_fs: String,
    pub parttype: String,
    pub mountpoint: Option<String>,
    pub format: bool,
    pub fs: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartMode {
    Wipe,
    Manual,
}

#[derive(Clone, Debug)]
pub struct InstallState {
    pub lang: Lang,
    pub username: String,
    pub password: String,
    pub password2: String,
    pub root_password: String,
    pub root_password2: String,
    pub hostname: String,
    pub profiles: Vec<String>,
    pub disk: Option<String>,
    pub disk_desc: Option<String>,
    pub disk_size: u64,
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
    pub kernel_desc: String,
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
    pub manual_parts_disk: Option<String>,
    pub sector_size: u64,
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
            disk_desc: None,
            disk_size: 0,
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
            kernel_desc: "linux-cachyos-bore".into(),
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
            manual_parts_disk: None,
            sector_size: 512,
        }
    }
}

impl InstallState {
    pub fn has_plume(&self) -> bool {
        self.profiles.iter().any(|p| p == "Plume")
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
            .filter(|p| *p != "Plume")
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
    ("et", "Эстонская (et)", "Estonian (et)"),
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
