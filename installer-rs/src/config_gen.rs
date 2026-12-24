use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::state::{InstallState, Lang, PartMode, KB_TOGGLES, KERNEL_CHOICES, PRIMARY_KB_LAYOUTS};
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

    let kernels: Vec<&str> = KERNEL_CHOICES
        .iter()
        .find(|(k, _, _)| *k == s.kernel)
        .map(|(_, _, p)| p.to_vec())
        .unwrap_or_else(|| vec!["linux-cachyos-bore"]);
    let grub_top_level_line = if kernels.len() > 1 {
        format!("set_grub_var GRUB_TOP_LEVEL '\"/boot/vmlinuz-{}\"'\n", kernels[0])
    } else {
        String::new()
    };

    cmds.push(format!(
        "set -e\nrm -f /etc/os-release\ncat > /etc/os-release <<'OSREOF'\nNAME=\"Ouvert Linux\"\nPRETTY_NAME=\"Ouvert Linux\"\nID=ouvert\nID_LIKE=arch\nBUILD_ID=rolling\nANSI_COLOR=\"38;2;46;159;240\"\nLOGO=ouvert\nOSREOF\nset_grub_var() {{\n  k=\"$1\"; v=\"$2\"\n  if grep -q \"^${{k}}=\" /etc/default/grub; then\n    sed -i \"s|^${{k}}=.*|${{k}}=${{v}}|\" /etc/default/grub\n  elif grep -q \"^#${{k}}=\" /etc/default/grub; then\n    sed -i \"s|^#${{k}}=.*|${{k}}=${{v}}|\" /etc/default/grub\n  else\n    printf '%s=%s\\n' \"$k\" \"$v\" >> /etc/default/grub\n  fi\n}}\nset_grub_var GRUB_DISTRIBUTOR '\"Ouvert\"'\nset_grub_var GRUB_BACKGROUND '\"/usr/share/ouvert/grub-bg.png\"'\nset_grub_var GRUB_TERMINAL_OUTPUT 'console'\nset_grub_var GRUB_DISABLE_OS_PROBER 'false'\nset_grub_var GRUB_DISABLE_BOOTNEXT 'true'\n{grub_top_level_line}grub-mkconfig -o /boot/grub/grub.cfg\n"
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

fn build_disk_config(s: &InstallState) -> Value {
    let uefi = sys::is_uefi();
    let disk_path = s.disk_path().unwrap_or_default();

    if s.part_mode == PartMode::Manual {
        let has_sep_esp = uefi
            && s.manual_parts
                .iter()
                .any(|p| p.mountpoint.as_deref() == Some("/efi"));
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
                    let fl = if has_sep_esp {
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
    if s.gfx == NVIDIA_OPEN_GFX {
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
    let kernels: Vec<&str> = KERNEL_CHOICES
        .iter()
        .find(|(k, _, _)| *k == s.kernel)
        .map(|(_, _, p)| p.to_vec())
        .unwrap_or_else(|| vec!["linux-cachyos-bore"]);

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

    let removable = !s.reuses_esp();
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
        "kernels": kernels,
        "bootloader_config": {"bootloader": "Grub", "uki": false, "removable": removable},
        "disk_config": build_disk_config(s),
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
        "profile_config": {
            "gfx_driver": s.gfx,
            "greeter": s.selected_greeter(),
            "profile": {
                "main": "Desktop",
                "details": s.archinstall_profiles(),
                "custom_settings": custom_settings,
            },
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
