//! Профили Wi-Fi переносятся прямо из Live в NetworkManager цели.
//! Их содержимое не должно попадать в JSON и журнал команд archinstall.
pub mod iwd;

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use gtk4::glib::{KeyFile, KeyFileFlags};

fn deterministic_wifi_uuid(ssid: &str) -> String {
    // Стабильный FNV-1a 128-бит в формате RFC 4122, чтобы один SSID давал один UUID
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for &byte in format!("ouvert-wifi:{ssid}").as_bytes() {
        h1 ^= byte as u64;
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 = h2.wrapping_mul(0x0100_0000_01b3) ^ (byte as u64);
    }
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&h1.to_be_bytes());
    b[8..].copy_from_slice(&h2.to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let s = std::str::from_utf8(&bytes[i..i + 2]).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    Some(out)
}


fn profile(file: &Path) -> Option<(String, String)> {
    let secured = match file.extension()?.to_str()? {
        "psk" => true,
        "open" => false,
        _ => return None,
    };
    let name = file.file_stem()?.to_str()?;
    let ssid = match name.strip_prefix('=') {
        Some(hex) => String::from_utf8(decode_hex(hex)?).ok()?,
        None => name.to_string(),
    };
    if ssid.is_empty() || ssid.len() > 32 || ssid.contains('\0') {
        return None;
    }

    let uuid = deterministic_wifi_uuid(&ssid);
    let nm = KeyFile::new();
    nm.set_string("connection", "id", &ssid);
    nm.set_string("connection", "uuid", &uuid);
    nm.set_string("connection", "type", "wifi");
    nm.set_boolean("connection", "autoconnect", true);
    nm.set_string("wifi", "mode", "infrastructure");
    // Список байтов однозначен даже для SSID вида «123;» и с пробелами.
    let bytes: String = ssid.bytes().map(|b| format!("{b};")).collect();
    nm.set_value("wifi", "ssid", &bytes);
    if secured {
        let iwd = KeyFile::new();
        iwd.load_from_file(file, KeyFileFlags::NONE).ok()?;
        let secret = iwd.string("Security", "Passphrase").ok()
            .filter(|p| (8..=63).contains(&p.len()))
            .or_else(|| {
                iwd.string("Security", "PreSharedKey").ok()
                    .filter(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
            })?;
        nm.set_string("wifi-security", "key-mgmt", "wpa-psk");
        nm.set_string("wifi-security", "psk", &secret);
    }
    nm.set_string("ipv4", "method", "auto");
    nm.set_string("ipv6", "method", "auto");
    Some((format!("ouvert-{uuid}.nmconnection"), nm.to_data().to_string()))
}

pub fn transfer(source: &Path, target: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(source) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut count = 0;
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some((name, contents)) = profile(&entry.path()) else { continue };
        if count == 0 {
            let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
            if fs::canonicalize(parent)? != parent {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if !target.exists() {
                fs::DirBuilder::new().mode(0o700).create(target)?;
            }
            if fs::canonicalize(target)? != target {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        let path = target.join(name);
        let mut file = match File::options().write(true).mode(0o600).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        file.write_all(contents.as_bytes())?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn wifi_is_private_escaped_and_never_replaces_existing_files() {
        let tmp = gtk4::glib::mkdtemp(std::env::temp_dir().join("ouvert-wifi-XXXXXX")).unwrap();
        let dst = tmp.join("connections");
        fs::write(tmp.join("=4120423b.psk"), "[Security]\nPassphrase=with spaces;!\n").unwrap();
        fs::write(tmp.join("=00.open"), "").unwrap();
        fs::write(tmp.join("bad.psk"), "[Security]\nPreSharedKey=wrong\n").unwrap();
        symlink(tmp.join("=4120423b.psk"), tmp.join("link.psk")).unwrap();
        assert_eq!(transfer(&tmp, &dst).unwrap(), 1);
        let path = fs::read_dir(&dst).unwrap().next().unwrap().unwrap().path();
        let nm = KeyFile::new();
        nm.load_from_file(&path, KeyFileFlags::NONE).unwrap();
        assert_eq!(nm.string("connection", "id").unwrap(), "A B;");
        assert_eq!(nm.string("wifi", "ssid").unwrap(), "65;32;66;59;");
        assert_eq!(nm.string("wifi-security", "psk").unwrap(), "with spaces;!");
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(transfer(&tmp, &dst).unwrap(), 0);
        fs::remove_dir_all(tmp).unwrap();
    }
}
