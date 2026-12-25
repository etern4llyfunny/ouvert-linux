use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::state::{InstallState, Lang, PartMode, KB_TOGGLES, PRIMARY_KB_LAYOUTS};
use crate::sys;

pub const MIB: u64 = 1024 * 1024;
pub const ESP_MIB: u64 = 1024;
pub const FIRST_START_MIB: u64 = 1;
pub const ROOT_START_MIB: u64 = FIRST_START_MIB + ESP_MIB;

const REPO_NAME: &str = "ouvert";
const REPO_URL: &str = "file:///opt/ouvert-repo/x86_64";

const PACKAGES: &[&str] = &[
    "cachyos-keyring",
    "cachyos-mirrorlist",
    "cachyos-rate-mirrors",
    "paru",
    "ouvert-branding",
    "ouvert-keyring",
    "ouvert-updater",
    "os-prober",
    "dosfstools",
    "kitty",
    "zsh",
    "zsh-autosuggestions",
    "zsh-syntax-highlighting",
    "zsh-completions",
    "starship",
    "fastfetch",
    "cmatrix",
    "cava",
    "git",
    "base-devel",
    "flatpak",
    "dconf",
];

const CYRILLIC_FONTS: &[&str] = &[
    "cyr-sun16",
    "UniCyr_8x16",
    "LatKaCyrHeb-16",
    "LatArCyrHeb-16",
    "Cyr_a8x16",
];
const DEFAULT_FONT: &str = "default8x16";

pub fn use_subvols(s: &InstallState) -> bool {
    s.fs == "btrfs" && s.btrfs_subvols
}

pub fn use_separate_home(s: &InstallState) -> bool {
    s.separate_home && !use_subvols(s)
}

pub fn available_mib(s: &InstallState) -> u64 {
    let total_mib = s.disk.as_ref().map_or(0, |d| d.size_bytes / MIB);
    if sys::is_uefi() {
        total_mib.saturating_sub(1)
    } else {
        total_mib
    }
}

pub fn max_root_gib(s: &InstallState) -> u32 {
    let avail = available_mib(s);
    let need = ROOT_START_MIB + 8 * 1024;
    if avail <= need {
        1
    } else {
        ((avail - need) / 1024).max(1) as u32
    }
}

pub fn resolve_keyboard(s: &InstallState) -> (String, Vec<String>, String) {
    let supported = |layout: &str| PRIMARY_KB_LAYOUTS.iter().any(|(key, _, _)| *key == layout);
    let l1 = if supported(&s.kb_layout1) { s.kb_layout1.as_str() } else { "us" };
    let console_km = match l1 {
        "ee" => "et",
        "gb" => "uk",
        "kz" => "kazakh",
        "pt" => "pt-latin9",
        "se" => "sv-latin1",
        "tr" => "trq",
        other => other,
    }.to_string();
    let mut layouts = vec![l1.to_string()];
    if supported(&s.kb_layout2) && s.kb_layout2 != l1 {
        layouts.push(s.kb_layout2.clone());
    }
    let toggle = if KB_TOGGLES.iter().any(|(k, _, _, _, _)| *k == s.kb_toggle) {
        s.kb_toggle.as_str()
    } else {
        "grp:alt_shift_toggle"
    };
    let opts = if layouts.len() >= 2 {
        toggle.to_string()
    } else {
        String::new()
    };
    (console_km, layouts, opts)
}

pub fn pick_console_font(lang: Lang) -> String {
    if lang != Lang::Ru {
        return DEFAULT_FONT.into();
    }
    let mut have = HashSet::new();
    if let Ok(rd) = fs::read_dir("/usr/share/kbd/consolefonts") {
        for e in rd.flatten() {
            if let Some(name) = e.file_name().to_str() {
                if name.ends_with(".gz") {
                    if let Some(stem) = name.split('.').next() {
                        have.insert(stem.to_string());
                    }
                }
            }
        }
    }
    for &f in CYRILLIC_FONTS {
        if have.contains(f) {
            return f.into();
        }
    }
    DEFAULT_FONT.into()
}

fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn build_zsh_setup() -> String {
    r#"cat > /etc/skel/.zshrc <<'ZSHEOF'
# Ouvert Linux default Zsh configuration
HISTFILE=~/.zsh_history
HISTSIZE=10000
SAVEHIST=10000
setopt SHARE_HISTORY HIST_IGNORE_DUPS HIST_IGNORE_SPACE AUTO_CD

autoload -Uz compinit && compinit
zstyle ':completion:*' menu select
zstyle ':completion:*' matcher-list 'm:{a-zA-Z}={A-Za-z}'

bindkey -e
bindkey '^[[H' beginning-of-line
bindkey '^[[F' end-of-line
bindkey '^[[3~' delete-char
bindkey '^[[1;5C' forward-word
bindkey '^[[1;5D' backward-word

alias ls='ls --color=auto'
alias ll='ls -lah --color=auto'
alias grep='grep --color=auto'

[ -f /usr/share/zsh/plugins/zsh-autosuggestions/zsh-autosuggestions.zsh ] && \
  source /usr/share/zsh/plugins/zsh-autosuggestions/zsh-autosuggestions.zsh
[ -f /usr/share/zsh/plugins/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ] && \
  source /usr/share/zsh/plugins/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh

if [ "$TERM" = "linux" ] && [ -f "$HOME/.config/starship-tty.toml" ]; then
  export STARSHIP_CONFIG="$HOME/.config/starship-tty.toml"
fi
command -v starship >/dev/null 2>&1 && eval "$(starship init zsh)"
command -v fastfetch >/dev/null 2>&1 && fastfetch
ZSHEOF
mkdir -p /etc/skel/.config
cat > /etc/skel/.config/starship.toml <<'STAREOF'
add_newline = false
format = "$username$directory$git_branch$git_status$character"

[username]
style_user = "bold cyan"
format = "[$user]($style) "
show_always = false

[directory]
style = "bold blue"
truncation_length = 3
truncate_to_repo = true

[git_branch]
symbol = "git:"
style = "bold purple"
format = "[$symbol$branch]($style) "

[git_status]
style = "bold yellow"

[character]
success_symbol = "[❯](bold green)"
error_symbol = "[❯](bold red)"
STAREOF
cat > /etc/skel/.config/starship-tty.toml <<'STARTTYEOF'
add_newline = false
format = "$username$directory$git_branch$git_status$character"

[username]
style_user = "bold cyan"
format = "[$user]($style) "
show_always = false

[directory]
style = "bold blue"
truncation_length = 3
truncate_to_repo = true

[git_branch]
symbol = "git:"
style = "bold purple"
format = "[$symbol$branch]($style) "

[git_status]
style = "bold yellow"

[character]
success_symbol = "[>](bold green)"
error_symbol = "[>](bold red)"
STARTTYEOF
if [ -f /etc/default/useradd ]; then
  sed -i 's|^SHELL=.*|SHELL=/usr/bin/zsh|' /etc/default/useradd || true
fi
"#.to_string()
}

/// useradd уже создал домашний каталог. В сохранённом /home не перезаписываем
/// файлы пользователя и не обходим каталоги с правами root.
fn user_defaults(user: &str) -> Option<String> {
    if !sys::valid_username_fmt(user) {
        return None;
    }
    Some(format!(r#"set -eu
u='{user}'
usermod --shell /usr/bin/zsh -- "$u"
runuser -u "$u" -- /bin/sh -eu <<'OUVERT_USER'
cd -- "$HOME"
if [ ! -e .zshrc ] && [ ! -L .zshrc ]; then
    cp --update=none /etc/skel/.zshrc .zshrc
fi
if [ ! -L .config ]; then
    mkdir -p .config
    for name in starship.toml starship-tty.toml kxkbrc cosmic fastfetch; do
        src="/etc/skel/.config/$name"
        dst=".config/$name"
        if [ -e "$src" ] && [ ! -e "$dst" ] && [ ! -L "$dst" ]; then
            cp -R --update=none "$src" "$dst"
        fi
    done
fi
OUVERT_USER
"#))
}

pub fn build_custom_commands(s: &InstallState) -> Vec<String> {
    build_custom_commands_for(s, sys::is_uefi())
}

fn build_custom_commands_for(s: &InstallState, uefi: bool) -> Vec<String> {
    let mut cmds = Vec::new();
    let (console_km, layouts, opts) = resolve_keyboard(s);
    {
        let layout = layouts.join(",");
        let variant = ",".repeat(layout.matches(',').count());
        let (_, _, _, gnome_fwd, gnome_back) = KB_TOGGLES
            .iter()
            .copied()
            .find(|(k, _, _, _, _)| *k == opts)
            .unwrap_or(KB_TOGGLES[0]);

        cmds.push(format!(
            "touch /etc/vconsole.conf\nsed -i '/^KEYMAP=/d;/^XKBLAYOUT=/d;/^XKBMODEL=/d;/^XKBVARIANT=/d;/^XKBOPTIONS=/d' /etc/vconsole.conf || true\ncat >> /etc/vconsole.conf <<'VCEOF'\nKEYMAP={console_km}\nXKBLAYOUT={layout}\nXKBMODEL=pc105+inet\nXKBVARIANT={variant}\nXKBOPTIONS={opts}\nVCEOF\n"
        ));

        cmds.push(format!(
            "mkdir -p /etc/X11/xorg.conf.d\ncat > /etc/X11/xorg.conf.d/00-keyboard.conf <<'XORGEOF'\nSection \"InputClass\"\n        Identifier \"system-keyboard\"\n        MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"{layout}\"\n        Option \"XkbModel\" \"pc105+inet\"\n        Option \"XkbVariant\" \"{variant}\"\n        Option \"XkbOptions\" \"{opts}\"\nEndSection\nXORGEOF\n"
        ));

        let srcs = layouts
            .iter()
            .map(|l| format!("('xkb', '{}')", l.trim()))
            .collect::<Vec<_>>()
            .join(", ");

        let xkb_options = if opts.is_empty() { "[]".into() } else { format!("['{opts}']") };
        let mut bindings = String::new();
        if !opts.is_empty() {
            for section in ["org/gnome/desktop/wm/keybindings", "org/cinnamon/desktop/keybindings/wm"] {
                bindings.push_str(&format!(
                    "\n[{section}]\nswitch-input-source={gnome_fwd}\nswitch-input-source-backward={gnome_back}\n"
                ));
            }
        }
        cmds.push(format!(r#"set -e
mkdir -p /etc/xdg /etc/skel/.config /etc/dconf/profile /etc/dconf/db/local.d
cat > /etc/skel/.config/kxkbrc <<'KXKBEOF'
[Layout]
DisplayNames={variant}
LayoutList={layout}
Model=pc105
Options={opts}
SwitchMode=Global
Use=true
ResetOldOptions=true
KXKBEOF
cp /etc/skel/.config/kxkbrc /etc/xdg/kxkbrc
[ -f /etc/dconf/profile/user ] || cat > /etc/dconf/profile/user <<'USRPEOF'
user-db:user
system-db:local
USRPEOF
cat > /etc/dconf/db/local.d/02-ouvert-keyboard <<'KBDEOF'
[org/gnome/desktop/input-sources]
sources=[{srcs}]
xkb-options={xkb_options}

[org/cinnamon/desktop/input-sources]
sources=[{srcs}]
{bindings}KBDEOF
dconf update
touch /etc/environment
sed -i '/^XKB_DEFAULT_LAYOUT=/d;/^XKB_DEFAULT_OPTIONS=/d' /etc/environment
printf 'XKB_DEFAULT_LAYOUT={layout}\nXKB_DEFAULT_OPTIONS={opts}\n' >> /etc/environment
"#));
    }

    cmds.push(
        "grep -qxF 'en_US.UTF-8 UTF-8' /etc/locale.gen || echo 'en_US.UTF-8 UTF-8' >> /etc/locale.gen\nlocale-gen || true\n".into(),
    );

    cmds.push(crate::repositories::setup_command(s.has_plume()));

    cmds.push(
        "flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo || true\n".into(),
    );

    cmds.push(
        "set -e\nmkdir -p /etc/waterfox/policies\ncat > /etc/waterfox/policies/policies.json <<'DDGEOF'\n{\n  \"policies\": {\n    \"AppAutoUpdate\": false,\n    \"ManualAppUpdateOnly\": true,\n    \"SearchEngines\": {\n      \"Default\": \"DuckDuckGo\"\n    }\n  }\n}\nDDGEOF\n".into(),
    );

    // В старом /boot могут остаться ядра без модулей в новой системе.
    // 10_linux иначе сам выбирает первое по сортировке файлов.
    let primary = s.kernel_packages()[0];
    // При сбросе NVRAM сохранится запасной путь. Заполняем его только
    // на новой ESP и никогда не заменяем чужой BOOTX64.EFI.
    // archinstall монтирует vfat с fmask=0177,dmask=0077 без quiet,
    // поэтому chmod (включая install -m) на ESP падает с EPERM.
    if uefi && !s.reuses_esp() && !s.grub_removable() {
        let esp = if s.separate_efi() { "/efi" } else { "/boot" };
        cmds.push(format!(r#"set -e
cd {esp}/EFI
if [ ! -e BOOT/BOOTX64.EFI ]; then
  mkdir -p BOOT
  cp -- GRUB/grubx64.efi BOOT/BOOTX64.EFI
fi
"#));
    }
    let filter = if s.part_mode == PartMode::Manual && s.manual_parts.iter()
        .any(|p| p.mountpoint.as_deref() == Some("/boot") && !p.format)
    {
        // Запоминаем только оставшиеся образы. Тот же фильтр нужен при
        // последующих grub-mkconfig, когда Live уже отключена.
        let selected = s.kernel_packages().iter().map(|p| format!("/boot/vmlinuz-{p}"))
            .collect::<Vec<_>>().join("|");
        include_str!("grub_preserve.sh").replace("@SELECTED@", &selected)
    } else {
        String::new()
    };

    cmds.push(format!(
        r#"set -e
rm -f /etc/os-release
cat > /etc/os-release <<'OSREOF'
NAME="Ouvert Linux"
PRETTY_NAME="Ouvert Linux"
ID=ouvert
ID_LIKE=arch
BUILD_ID=rolling
ANSI_COLOR="38;2;46;159;240"
LOGO=ouvert
OSREOF
set_grub_var() {{
  k="$1"; v="$2"
  if grep -q "^${{k}}=" /etc/default/grub; then
    sed -i "s|^${{k}}=.*|${{k}}=${{v}}|" /etc/default/grub
  elif grep -q "^#${{k}}=" /etc/default/grub; then
    sed -i "s|^#${{k}}=.*|${{k}}=${{v}}|" /etc/default/grub
  else
    printf '%s=%s\n' "$k" "$v" >> /etc/default/grub
  fi
}}
set_grub_var GRUB_DISTRIBUTOR '"Ouvert"'
if grep -q '^GRUB_BACKGROUND=' /etc/default/grub; then
  sed -i 's|^GRUB_BACKGROUND=|#GRUB_BACKGROUND=|' /etc/default/grub
fi
grub_theme_src=/usr/share/grub/themes/ouvert
grub_theme="$grub_theme_src/theme.txt"
if [ -f "$grub_theme" ] && [ -r /usr/share/grub/grub-mkconfig_lib ] && ! (
  pkgdatadir=/usr/share/grub
  . /usr/share/grub/grub-mkconfig_lib
  if [ -r /etc/default/grub ]; then
    . /etc/default/grub >/dev/null 2>&1 || true
  fi
  is_path_readable_by_grub "$grub_theme"
); then
  if [ -d /boot/grub ]; then
    grub_theme_dst=/boot/grub/themes/ouvert
    grub_theme_tmp="/boot/grub/themes/.ouvert-new.$$"
    rm -rf "$grub_theme_tmp"
    if mkdir -p "$grub_theme_tmp" && cp -r --no-preserve=ownership,mode "$grub_theme_src/." "$grub_theme_tmp/"; then
      rm -rf "$grub_theme_dst"
      mv "$grub_theme_tmp" "$grub_theme_dst"
      grub_theme="$grub_theme_dst/theme.txt"
    else
      rm -rf "$grub_theme_tmp"
      exit 1
    fi
  fi
fi
set_grub_var GRUB_THEME "\"$grub_theme\""
set_grub_var GRUB_TERMINAL_OUTPUT 'gfxterm'
set_grub_var GRUB_GFXMODE 'auto'
set_grub_var GRUB_GFXPAYLOAD_LINUX 'keep'
set_grub_var GRUB_DISABLE_OS_PROBER 'false'
set_grub_var GRUB_DISABLE_BOOTNEXT 'true'
set_grub_var GRUB_DEFAULT 0
set_grub_var GRUB_SAVEDEFAULT false
set_grub_var GRUB_TOP_LEVEL '"/boot/vmlinuz-{primary}"'
if [ -f /boot/grub/grubenv ] && grub-editenv /boot/grub/grubenv list | grep -q '^next_entry='; then
  grub-editenv /boot/grub/grubenv unset next_entry
fi
{filter}
grub-mkconfig -o /boot/grub/grub.cfg
"#
    ));

    if s.has_plume() && s.selected_greeter() == "lightdm-gtk-greeter" && s.profiles.len() > 1 {
        cmds.push(
            "if [ -f /etc/lightdm/lightdm.conf ]; then\n  if grep -q '^user-session=' /etc/lightdm/lightdm.conf; then\n    sed -i 's|^user-session=.*|user-session=plume|' /etc/lightdm/lightdm.conf\n  elif grep -q '^#user-session=' /etc/lightdm/lightdm.conf; then\n    sed -i 's|^#user-session=.*|user-session=plume|' /etc/lightdm/lightdm.conf\n  elif grep -q '^\\[Seat:\\*\\]$' /etc/lightdm/lightdm.conf; then\n    sed -i '/^\\[Seat:\\*\\]$/a user-session=plume' /etc/lightdm/lightdm.conf\n  fi\nfi\n".into(),
        );
    }

    cmds.push(
        "mkdir -p /etc/dconf/profile /etc/dconf/db/gdm.d\n[ -f /etc/dconf/profile/gdm ] || cat > /etc/dconf/profile/gdm <<'GDMPEOF'\nuser-db:user\nsystem-db:gdm\nfile-db:/usr/share/gdm/greeter-dconf-defaults\nGDMPEOF\ncat > /etc/dconf/db/gdm.d/07-ouvert-nologo <<'GDMLEOF'\n[org/gnome/login-screen]\nlogo=''\nGDMLEOF\nif command -v dconf >/dev/null 2>&1; then\n  mkdir -p /etc/dconf/profile /etc/dconf/db/local.d\n  [ -f /etc/dconf/profile/user ] || cat > /etc/dconf/profile/user <<'USRPEOF'\nuser-db:user\nsystem-db:local\nUSRPEOF\n  cat > /etc/dconf/db/local.d/01-ouvert-background <<'BGEOF'\n[org/gnome/desktop/background]\npicture-uri='file:///usr/share/wallpapers/Ouvert/ouvert.png'\npicture-uri-dark='file:///usr/share/wallpapers/Ouvert/ouvert.png'\npicture-options='zoom'\n\n[org/cinnamon/desktop/background]\npicture-uri='file:///usr/share/wallpapers/Ouvert/ouvert.png'\nBGEOF\n  dconf update || true\nfi\nif [ -d /usr/share/backgrounds/xfce ]; then\n  for f in /usr/share/backgrounds/xfce/*; do\n    cp -f /usr/share/wallpapers/Ouvert/ouvert.png \"$f\" || true\n  done\nfi\nif [ -d /usr/share/wallpapers/Next/contents ]; then\n  for f in /usr/share/wallpapers/Next/contents/images/*.png /usr/share/wallpapers/Next/contents/images_dark/*.png; do\n    cp -f /usr/share/wallpapers/Ouvert/ouvert.png \"$f\" || true\n  done\nfi\ngrep -qF '# Ouvert Linux' /etc/skel/.bashrc || printf '\\n# Ouvert Linux\\ncommand -v fastfetch >/dev/null 2>&1 && fastfetch\\n' >> /etc/skel/.bashrc\n".into(),
    );

    cmds.push(build_zsh_setup());
    cmds.extend(user_defaults(&s.username));
    cmds
}

fn size_val(s: &InstallState, unit: &str, value: u64) -> Value {
    json!({
        "value": value,
        "unit": unit,
        "sector_size": { "value": s.disk.as_ref().map_or(512, |d| d.sector_size), "unit": "B" }
    })
}

fn build_disk_config(s: &InstallState, uefi: bool) -> Value {
    let disk_path = s.disk_path().unwrap_or_default();

    if s.part_mode == PartMode::Manual {
        let has_sep_esp = uefi && s.separate_efi();
        let mut out = Vec::new();
        for p in &s.manual_parts {
            let Some(ref mp) = p.mountpoint else { continue };
            let fmt = p.format;
            let (fs_type, mountpoint, flags): (String, Option<String>, Vec<&str>) = match mp.as_str()
            {
                "swap" => ("linux-swap".into(), None, vec!["swap"]),
                "/efi" => {
                    let fst = if fmt || p.cur_fs.is_empty() {
                        "fat32".into()
                    } else {
                        p.cur_fs.clone()
                    };
                    (fst, Some(mp.clone()), if uefi { vec!["esp"] } else { vec!["boot"] })
                }
                "/boot" => {
                    let mut fst = if fmt {
                        p.fs.clone()
                    } else if !p.cur_fs.is_empty() {
                        p.cur_fs.clone()
                    } else {
                        "ext4".into()
                    };
                    // archinstall ищет /boot по BOOT. В GPT parted считает этот
                    // флаг синонимом ESP. Для нового отдельного /boot выставляем
                    // тип XBOOTLDR последним. Существующие разделы не меняем.
                    let fl = if (has_sep_esp || !uefi) && fmt && gtk4::glib::uuid_string_is_valid(&p.parttype) {
                        vec!["boot", "bls_boot"]
                    } else if has_sep_esp {
                        vec!["boot"]
                    } else if uefi {
                        if fmt {
                            fst = "fat32".into();
                        }
                        vec!["boot", "esp"]
                    } else {
                        vec!["boot"]
                    };
                    (fst, Some(mp.clone()), fl)
                }
                _ => {
                    let fst = if fmt {
                        p.fs.clone()
                    } else if !p.cur_fs.is_empty() {
                        p.cur_fs.clone()
                    } else {
                        "ext4".into()
                    };
                    (fst, Some(mp.clone()), Vec::new())
                }
            };
            let mount_opts: Vec<&str> = if fmt && fs_type == "btrfs" {
                vec!["compress=zstd"]
            } else {
                Vec::new()
            };
            out.push(json!({
                "obj_id": uuid_v4(),
                "status": if fmt { "modify" } else { "existing" },
                "type": "primary",
                "fs_type": fs_type,
                "mountpoint": mountpoint,
                "flags": flags,
                "dev_path": p.path,
                "btrfs": [],
                "mount_options": mount_opts,
                "start": size_val(s, "B", p.start),
                "size": size_val(s, "B", p.size),
            }));
        }
        return json!({
            "config_type": "manual_partitioning",
            "device_modifications": [{
                "device": disk_path,
                "wipe": false,
                "partitions": out,
            }]
        });
    }

    // Режим «Стереть диск»
    let avail = available_mib(s);
    let subvols = use_subvols(s);
    let sep_home = use_separate_home(s);
    let mount_opts: Vec<&str> = if s.fs == "btrfs" && s.btrfs_compress {
        vec!["compress=zstd"]
    } else {
        Vec::new()
    };

    let boot_id = uuid_v4();
    let boot = json!({
        "obj_id": boot_id,
        "status": "create",
        "type": "primary",
        "fs_type": "fat32",
        "mountpoint": "/boot",
        "flags": if uefi { vec!["boot", "esp"] } else { vec!["boot"] },
        "dev_path": Value::Null,
        "btrfs": [],
        "mount_options": [],
        "start": size_val(s, "MiB", FIRST_START_MIB),
        "size": size_val(s, "MiB", ESP_MIB),
    });

    let root_mib = if sep_home {
        (s.root_size_gib as u64 * 1024).max(1)
    } else {
        avail.saturating_sub(ROOT_START_MIB).max(1)
    };
    let root_id = uuid_v4();
    let btrfs_sv = if subvols {
        json!([
            {"name": "@", "mountpoint": "/"},
            {"name": "@home", "mountpoint": "/home"},
            {"name": "@log", "mountpoint": "/var/log"},
            {"name": "@pkg", "mountpoint": "/var/cache/pacman/pkg"},
        ])
    } else {
        json!([])
    };
    let root = json!({
        "obj_id": root_id,
        "status": "create",
        "type": "primary",
        "fs_type": s.fs,
        "mountpoint": if subvols { Value::Null } else { json!("/") },
        "flags": [],
        "dev_path": Value::Null,
        "btrfs": btrfs_sv,
        "mount_options": mount_opts,
        "start": size_val(s, "MiB", ROOT_START_MIB),
        "size": size_val(s, "MiB", root_mib),
    });

    let mut enc_ids = vec![root_id];
    let mut parts = vec![boot, root];

    if sep_home {
        let home_start = ROOT_START_MIB + root_mib;
        let home_mib = avail.saturating_sub(home_start).max(1);
        let home_id = uuid_v4();
        enc_ids.push(home_id.clone());
        parts.push(json!({
            "obj_id": home_id,
            "status": "create",
            "type": "primary",
            "fs_type": s.fs,
            "mountpoint": "/home",
            "flags": if uefi { vec!["linux-home"] } else { Vec::<&str>::new() },
            "dev_path": Value::Null,
            "btrfs": [],
            "mount_options": mount_opts,
            "start": size_val(s, "MiB", home_start),
            "size": size_val(s, "MiB", home_mib),
        }));
    }

    let mut cfg = json!({
        "config_type": "default_layout",
        "device_modifications": [{
            "device": disk_path,
            "wipe": true,
            "partitions": parts,
        }]
    });
    if s.luks && !s.luks_password.is_empty() {
        cfg["disk_encryption"] = json!({
            "encryption_type": "luks",
            "partitions": enc_ids,
            "lvm_volumes": [],
        });
    }
    cfg
}

pub const NVIDIA_OPEN_GFX: &str = "Nvidia (open kernel module for newer GPUs, Turing+)";

pub fn build_packages(s: &InstallState) -> Vec<String> {
    let mut pkgs: Vec<String> = PACKAGES.iter().map(|p| (*p).to_string()).collect();
    if s.has_plume() {
        pkgs.push("plume".into());
    }
    if !s.browser.is_empty() {
        pkgs.push(s.browser.clone());
    }
    if s.protonup {
        pkgs.push("protonup-qt".into());
    }
    let editor = s.effective_editor();
    if !editor.is_empty() {
        pkgs.push(editor.into());
    }
    let has_multilib = s.repos.iter().any(|r| r == "multilib");
    if !s.no_desktop() && s.gfx == NVIDIA_OPEN_GFX {
        pkgs.push("nvidia-utils".into());
        if has_multilib {
            pkgs.push("lib32-nvidia-utils".into());
        }
    }
    if has_multilib {
        pkgs.push("steam".into());
    }
    pkgs
}

pub fn build_config(s: &InstallState) -> Value {
    let ru = s.lang == Lang::Ru;
    let (console_km, _, _) = resolve_keyboard(s);

    let mut custom_settings = serde_json::Map::new();
    for p in &s.profiles {
        if matches!(p.as_str(), "Hyprland" | "Sway") {
            custom_settings.insert(p.clone(), json!({"seat_access": "polkit"}));
        }
    }

    let tz = s
        .timezone
        .clone()
        .unwrap_or_else(|| if ru { "Europe/Moscow" } else { "UTC" }.into());

    // Значение "testing" включает у archinstall ещё и multilib-testing,
    // независимо от отдельного флажка в интерфейсе.
    let mut repositories = Vec::new();
    for repo in &s.repos {
        match repo.as_str() {
            "testing" => repositories.extend(["core-testing", "extra-testing"]),
            "multilib" | "multilib-testing" => repositories.push(repo.as_str()),
            _ => {}
        }
    }

    json!({
        "version": "4.4",
        "archinstall-language": "English",
        "hostname": if s.hostname.is_empty() { "ouvert" } else { s.hostname.as_str() },
        "kernels": s.kernel_packages(),
        "bootloader_config": {"bootloader": "Grub", "uki": false, "removable": s.grub_removable()},
        "disk_config": build_disk_config(s, sys::is_uefi()),
        "locale_config": {
            "kb_layout": console_km,
            "sys_enc": "UTF-8",
            "sys_lang": if ru { "ru_RU" } else { "en_US" },
            "console_font": pick_console_font(s.lang),
        },
        "network_config": {"type": "nm"},
        "app_config": {
            "audio_config": {"audio": "pipewire"},
            "bluetooth_config": {"enabled": true},
            "print_service_config": {"enabled": true},
        },
        "mirror_config": {
            "optional_repositories": repositories,
            "custom_repositories": [{
                "name": REPO_NAME,
                "url": REPO_URL,
                "sign_check": "Never",
                "sign_option": "TrustAll",
            }],
        },
        "profile_config": if s.no_desktop() {
            json!({
                "gfx_driver": Value::Null,
                "greeter": Value::Null,
                "profile": {
                    "main": "Minimal",
                    "details": [],
                    "custom_settings": {},
                },
            })
        } else {
            json!({
                "gfx_driver": s.gfx,
                "greeter": s.selected_greeter(),
                "profile": {
                    "main": "Desktop",
                    "details": s.archinstall_profiles(),
                    "custom_settings": custom_settings,
                },
            })
        },
        "swap": {"enabled": true, "algorithm": "zstd"},
        "ntp": true,
        "timezone": tz,
        "packages": build_packages(s),
        "custom_commands": build_custom_commands(s),
        "pacman_config": {"color": true, "parallel_downloads": 5},
        "script": "guided",
    })
}

pub fn build_creds(s: &InstallState) -> Value {
    let mut creds = json!({
        "users": [{
            "username": s.username,
            "!password": s.password,
            "sudo": true,
        }]
    });
    if !s.root_password.is_empty() {
        creds["!root-password"] = json!(s.root_password);
    }
    if s.part_mode != PartMode::Manual && s.luks && !s.luks_password.is_empty() {
        creds["encryption_password"] = json!(s.luks_password);
    }
    creds
}

/// archinstall принимает пути. Файлы без имён живут в tmpfs до закрытия
/// дескрипторов, в том числе при ошибке запуска или аварийном выходе.
pub struct ConfigFiles {
    config: fs::File,
    creds: fs::File,
}

impl ConfigFiles {
    pub fn new(s: &InstallState, dir: &Path) -> std::io::Result<Self> {
        let store = |value: Value| -> std::io::Result<fs::File> {
            let file = fs::File::options()
                .read(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_TMPFILE)
                .open(dir)?;
            serde_json::to_writer(&file, &value)?;
            Ok(file)
        };
        Ok(Self {
            config: store(build_config(s))?,
            creds: store(build_creds(s))?,
        })
    }

    pub fn paths(&self) -> [PathBuf; 2] {
        [&self.config, &self.creds].map(|file| {
            PathBuf::from(format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    fn partition(path: &str, mp: &str, fs: &str) -> crate::state::ManualPart {
        crate::state::ManualPart {
            path: path.into(), size: 1024 * MIB, start: MIB,
            raw_fs: fs.into(), cur_fs: fs.into(), parttype: uuid_v4(),
            fs_uuid: None, part_uuid: None, mountpoint: Some(mp.into()),
            format: false, fs: fs.into(),
        }
    }

    #[test]
    fn manual_boot_types_preserve_existing_partitions_and_keep_esp_separate() {
        let mut plan = InstallState {
            part_mode: PartMode::Manual,
            manual_parts: vec![
                partition("/dev/vda4", "/boot", "ext4"),
                partition("/dev/vda6", "/efi", "fat32"),
            ],
            ..Default::default()
        };
        let boot = |p: &InstallState, uefi| {
            build_disk_config(p, uefi)["device_modifications"][0]["partitions"][0].clone()
        };
        assert_eq!(boot(&plan, true)["status"], "existing");
        assert_eq!(boot(&plan, true)["flags"], json!(["boot"]));
        assert!(plan.reuses_esp());
        assert!(!plan.grub_removable());
        plan.manual_parts[0].format = true;
        assert_eq!(boot(&plan, true)["flags"], json!(["boot", "bls_boot"]));
        assert_eq!(boot(&plan, true)["fs_type"], "ext4");
        plan.manual_parts.pop();
        assert_eq!(boot(&plan, true)["flags"], json!(["boot", "esp"]));
        assert_eq!(boot(&plan, true)["fs_type"], "fat32");
        assert_eq!(boot(&plan, false)["flags"], json!(["boot", "bls_boot"]));
        plan.manual_parts[0].parttype = "0x83".into();
        assert_eq!(boot(&plan, false)["flags"], json!(["boot"]));
    }

    #[test]
    fn register_internal_esp_even_when_formatted_and_preserve_shared_fallback() {
        let mut plan = InstallState {
            disk: Some(crate::state::DiskInfo {
                path: "/dev/vda".into(), size_bytes: 40 << 30, model: "VM".into(),
                sector_size: 512, sequence: 1, removable: false,
            }),
            part_mode: PartMode::Manual,
            manual_parts: vec![partition("/dev/vda1", "/boot", "fat32")],
            ..Default::default()
        };
        plan.manual_parts[0].format = true;
        assert!(!plan.reuses_esp());
        assert!(!plan.grub_removable());
        let cmds = build_custom_commands_for(&plan, true);
        let fallback = cmds.iter().find(|c| c.contains("BOOTX64.EFI")).unwrap();
        assert!(fallback.contains("mkdir -p BOOT\n  cp -- GRUB/grubx64.efi BOOT/BOOTX64.EFI"));
        assert!(!fallback.contains("install "));
        assert!(std::process::Command::new("bash").args(["-n", "-c", fallback]).status().unwrap().success());
        assert!(!build_custom_commands_for(&plan, false).join("\n").contains("BOOTX64.EFI"));
        plan.disk.as_mut().unwrap().removable = true;
        assert!(plan.grub_removable());
        assert!(!build_custom_commands_for(&plan, true).join("\n").contains("BOOTX64.EFI"));
        plan.manual_parts[0].format = false;
        assert!(plan.reuses_esp());
        assert!(!plan.grub_removable());
        assert!(!build_custom_commands_for(&plan, true).join("\n").contains("BOOTX64.EFI"));
    }

    #[test]
    fn preserved_boot_filters_only_old_images_across_grub_regeneration() {
        let mut plan = InstallState {
            part_mode: PartMode::Manual,
            manual_parts: vec![partition("/dev/vda4", "/boot", "ext4")],
            ..Default::default()
        };
        for (key, _, kernels) in crate::state::KERNEL_CHOICES {
            plan.kernel = key.to_string();
            let commands = build_custom_commands(&plan);
            let grub = commands.iter().find(|s| s.contains("GRUB_TOP_LEVEL")).unwrap();
            assert!(grub.contains("60-ouvert-kernels.cfg"));
            assert!(!grub.contains("@SELECTED@"));
            assert_eq!(grub.contains("/boot/vmlinuz-linux-lts"), kernels.contains(&"linux-lts"));
            assert!(!grub.contains("rm -f /boot"));
            assert!(std::process::Command::new("bash").args(["-n", "-c", grub]).status().unwrap().success());
        }
        plan.manual_parts[0].format = true;
        assert!(!build_custom_commands(&plan).join("\n").contains("60-ouvert-kernels.cfg"));
    }

    #[test]
    fn grub_filter_hides_only_unchanged_orphans_until_their_kernel_is_installed() {
        // Все пути генератора направлены в одноразовый каталог, без chroot и mount.
        let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-grub-XXXXXX")).unwrap();
        let setup = include_str!("grub_preserve.sh")
            .replace("@SELECTED@", "/boot/vmlinuz-linux")
            .replace("/boot/", "./boot/")
            .replace("/etc/", "./etc/")
            .replace("/usr/", "./usr/");
        let script = format!(r#"
mkdir -p boot usr/share/grub usr/lib/modules/lts
echo 'grub_file_is_not_garbage() {{ test -f "$1"; }}' > usr/share/grub/grub-mkconfig_lib
echo selected > boot/vmlinuz-linux
echo previous > boot/vmlinuz-linux-lts
{setup}
pkgdatadir=./usr/share/grub
. ./etc/default/grub.d/60-ouvert-kernels.cfg
. "$pkgdatadir/grub-mkconfig_lib"
test "$pkgdatadir" = ./usr/share/grub
grub_file_is_not_garbage ./boot/vmlinuz-linux
if grub_file_is_not_garbage ./boot/vmlinuz-linux-lts; then exit 2; fi
test "$(cat boot/vmlinuz-linux-lts)" = previous
echo linux-lts > usr/lib/modules/lts/pkgbase
echo different > usr/lib/modules/lts/vmlinuz
if grub_file_is_not_garbage ./boot/vmlinuz-linux-lts; then exit 3; fi
cp boot/vmlinuz-linux-lts usr/lib/modules/lts/vmlinuz
grub_file_is_not_garbage ./boot/vmlinuz-linux-lts
echo updated > boot/vmlinuz-linux-lts
grub_file_is_not_garbage ./boot/vmlinuz-linux-lts
"#);
        let status = std::process::Command::new("/bin/sh")
            .args(["-eu", "-c", &script, "./10_linux"])
            .current_dir(&dir).env_clear().env("PATH", "/usr/bin:/bin").env("TMPDIR", ".")
            .status().unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(status.success());
    }

    #[test]
    fn grub_theme_falls_back_to_boot_when_root_unreadable() {
        let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-theme-XXXXXX")).unwrap();
        let commands = build_custom_commands(&InstallState::default());
        let grub = commands.iter().find(|s| s.contains("GRUB_THEME")).unwrap();
        assert!(std::process::Command::new("bash").args(["-n", "-c", grub]).status().unwrap().success());
        let start = grub.find("grub_theme_src=").unwrap();
        let end = grub[start..].find("set_grub_var GRUB_TERMINAL_OUTPUT").unwrap() + start;
        let snippet = grub[start..end]
            .replace("/usr/share/grub", "./usr/share/grub")
            .replace("/etc/default/grub", "./etc/default/grub")
            .replace("/boot/grub", "./boot/grub");
        let script = format!(r#"
set -e
set_grub_var() {{ printf '%s=%s\n' "$1" "$2" > ./etc/default/grub; }}
mkdir -p boot/grub etc/default usr/share/grub/themes/ouvert
: > ./etc/default/grub
echo theme > ./usr/share/grub/themes/ouvert/theme.txt
echo 'is_path_readable_by_grub() {{ return 0; }}' > ./usr/share/grub/grub-mkconfig_lib
{snippet}
test "$(cat ./etc/default/grub)" = 'GRUB_THEME="./usr/share/grub/themes/ouvert/theme.txt"'
test ! -e ./boot/grub/themes/ouvert
echo 'is_path_readable_by_grub() {{ return 1; }}' > ./usr/share/grub/grub-mkconfig_lib
{snippet}
test "$(cat ./etc/default/grub)" = 'GRUB_THEME="./boot/grub/themes/ouvert/theme.txt"'
test "$(cat ./boot/grub/themes/ouvert/theme.txt)" = theme
"#);
        let status = std::process::Command::new("bash")
            .args(["-c", &script])
            .current_dir(&dir)
            .status()
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(status.success());
    }

    #[test]
    fn credentials_have_no_filename_and_expire_on_drop() {
        let s = InstallState {
            password: "fixture-secret".into(),
            root_password: "fixture-root".into(),
            luks: true,
            luks_password: "fixture-volume".into(),
            ..Default::default()
        };
        let dir = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-XXXXXX")).unwrap();
        let files = ConfigFiles::new(&s, &dir).unwrap();
        let [config, creds] = files.paths();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert_eq!(fs::metadata(&creds).unwrap().mode() & 0o777, 0o600);
        assert!(!fs::read_to_string(&config).unwrap().contains("fixture-"));
        let saved: Value = serde_json::from_slice(&fs::read(&creds).unwrap()).unwrap();
        assert_eq!(saved, build_creds(&s));
        drop(files);
        assert!(!creds.exists());
        fs::remove_dir(dir).unwrap();
    }
}
