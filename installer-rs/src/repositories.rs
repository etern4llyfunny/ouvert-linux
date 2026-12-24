//! Репозиторий Live нужен только до завершения установки пакетов.
//! Сетевые репозитории подключаются внутри целевой системы.
use crate::state::Lang;

const OUVERT: &str = "[ouvert]
SigLevel = Required
Server = https://github.com/etern4llyfunny/ouvert-repo/releases/download/x86_64";

const PLUME: &str = "[plume]
SigLevel = Optional TrustAll
Server = https://github.com/etern4llyfunny/plume/releases/download/pacman-rust";

fn sections(plume: bool) -> String {
    if plume {
        format!("{OUVERT}\n\n{PLUME}")
    } else {
        OUVERT.into()
    }
}

// archinstall может дважды записать [ouvert]. Убираем секции целиком,
// независимо от числа Server/Include, сохраняя остальные настройки и комментарии.
fn render_command(plume: bool) -> String {
    let managed = if plume { "ouvert|plume" } else { "ouvert" };
    format!(r#"awk '
    /^[[:space:]]*\[/ {{ skip = ($0 ~ /^[[:space:]]*\[({managed})\][[:space:]]*$/) }}
    !skip || /^[[:space:]]*#/ {{ print }}
' "$conf"
cat <<'OUVERT_REPOS'
{}
OUVERT_REPOS
"#, sections(plume))
}

pub fn setup_command(plume: bool) -> String {
    let repos = sections(plume);
    let render = render_command(plume);
    format!(r#"set -eu
conf=/etc/pacman.conf
next=$(mktemp /etc/pacman.conf.XXXXXXXX)
trap 'rm -f -- "$next"' EXIT
{{
{render}}} > "$next"
pacman-conf --config "$next" --repo-list >/dev/null
chmod 644 "$next"
mv -f -- "$next" "$conf"
trap - EXIT
rm -f /var/lib/pacman/sync/ouvert.{{db,files}}{{,.sig}}
pacman-key --populate ouvert cachyos
tmp_conf=$(mktemp)
trap 'rm -f -- "$tmp_conf"' EXIT
cat > "$tmp_conf" <<'OUVERT_SYNC'
[options]
Architecture = auto
SigLevel = Required DatabaseOptional

{repos}
OUVERT_SYNC
# Не обновляем базы системных пакетов отдельно от самих пакетов.
if ! timeout -k 10s 120s pacman -Sy --config "$tmp_conf"; then
    echo 'WARNING: repository sync failed. Retry with pacman -Syu after reboot.' >&2
fi
"#)
}

pub fn verify(conf: &str, plume: bool, lang: Lang) -> Result<(), String> {
    for (header, expected) in [("[ouvert]", Some(OUVERT)), ("[plume]", plume.then_some(PLUME))] {
        let mut active = false;
        let mut actual = Vec::new();
        for line in conf.lines().map(str::trim) {
            if line.starts_with('[') {
                active = line == header;
            }
            if active && !line.is_empty() && !line.starts_with('#') {
                actual.push(line);
            }
        }
        if actual.join("\n") != expected.unwrap_or_default() {
            return Err(match lang {
                Lang::Ru => format!("Проверьте секцию {header} в /etc/pacman.conf установленной системы."),
                Lang::En => format!("Check section {header} in the installed system's /etc/pacman.conf."),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config_gen, state::InstallState};
    use std::io::Write;
    use std::process::{Command, Stdio};

    // Выполняется только фильтр, без chroot, ключей и сетевых запросов.
    fn render(conf: &str, plume: bool) -> String {
        let mut child = Command::new("bash")
            .args(["-eu", "-c", &format!("conf=/dev/stdin\n{}", render_command(plume))])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(conf.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn only_plume_profiles_enable_rust_updates() {
        for (profiles, enabled) in [
            (vec!["Plume"], true),
            (vec!["GNOME", "Plume"], true),
            (vec!["Plume", "Sway"], true),
            (vec!["Xfce4"], false),
        ] {
            let s = InstallState {
                profiles: profiles.into_iter().map(String::from).collect(),
                ..Default::default()
            };
            let config = config_gen::build_config(&s);
            let pkgs = config["packages"].as_array().unwrap();
            assert_eq!(pkgs.iter().filter(|p| **p == "plume").count(), usize::from(enabled));
            assert!(!config["mirror_config"].to_string().contains("pacman-rust"));
            let cmd = setup_command(enabled);
            assert!(config["custom_commands"].as_array().unwrap().contains(&cmd.clone().into()));
            assert_eq!(cmd.contains(PLUME), enabled);
            assert!(Command::new("bash").args(["-n", "-c", &cmd]).status().unwrap().success());
        }
    }

    #[test]
    fn rewrite_preserves_other_sections_and_is_idempotent() {
        let source = "[options]\nSigLevel = Required DatabaseOptional\n[cachyos]\nServer = https://example.org/cachyos\n[core]\nServer = https://example.org/core\n";
        let local = "[ouvert]\nSigLevel = Never TrustAll\nServer = file:///opt/ouvert-repo/x86_64\nServer = file:///old\n";
        let extra = "[extra]\nServer = https://example.org/extra\n#[plume]\n";
        for plume in [true, false] {
            let before = format!("{source}{local}{extra}{local}");
            let after = render(&before, plume);
            assert!(after.starts_with(&format!("{source}{extra}")));
            assert!(!after.contains("file:///"));
            assert_eq!(render(&after, plume), after);
            verify(&after, plume, Lang::Ru).unwrap();
            assert!(verify(&after, !plume, Lang::En).is_err());
            assert!(verify(&format!("{after}{OUVERT}"), plume, Lang::En).is_err());
        }
        let old = format!("{source} [plume] \nServer = https://example.org/outdated\n{PLUME}\n");
        let new = render(&old, true);
        verify(&new, true, Lang::Ru).unwrap();
        assert!(verify(&new.replace("pacman-rust", "pacman"), true, Lang::En).is_err());
    }
}
