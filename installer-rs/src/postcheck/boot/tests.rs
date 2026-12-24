use super::*;

const BORE: &str = "linux-cachyos-bore";
const HEADER: &str = r#"if [ "${next_entry}" ]; then
   set default="${next_entry}"
else
   set default="0"
fi
"#;

fn mount(uuid: &str, fs: &str) -> Mount {
    Mount { device: String::new(), uuid: uuid.into(), fs: fs.into(), root: "/".into() }
}

fn entry(pkg: &str) -> String {
    format!(
        "menuentry 'Ouvert Linux' --class ouvert {{\n\
        search --no-floppy --fs-uuid --set=root BOOT\n\
        echo 'Loading Linux {pkg} ...'\n\
        linux\t/vmlinuz-{pkg} root=UUID=ROOT rw quiet\n\
        initrd\t/amd-ucode.img /initramfs-{pkg}.img\n\
        }}\n"
    )
}

fn menu(first: &str, second: &str) -> String {
    format!(
        "{HEADER}{}submenu 'Дополнительные параметры' {{\n{}{}}}\n\
        menuentry 'Windows Boot Manager' {{\nchainloader /EFI/Microsoft/Boot/bootmgfw.efi\n}}\n",
        entry(first),
        entry(first),
        entry(second)
    )
}

fn check(cfg: &str, key: &str) -> Result<(), String> {
    let plan = InstallState { kernel: key.into(), ..Default::default() };
    check_menu(cfg, &plan, &mount("ROOT", "btrfs"), &mount("BOOT", "ext4"), None)
}

#[test]
fn stale_lts_first_rejected_even_when_bore_is_in_the_submenu() {
    let cfg = menu("linux-lts", BORE);
    assert!(check(&cfg, "cachyos-bore").unwrap_err().contains(BORE));
    assert!(check(&cfg, "cachyos-bore+lts").is_err());
    assert!(check(&cfg, "linux-lts").is_ok());
    assert!(check(&menu(BORE, "linux-lts"), "cachyos-bore+lts").is_ok());
    assert!(check(&menu(BORE, "linux"), "cachyos-bore+lts").is_err());
    assert!(check(&menu("linux", "linux-lts"), "linux").is_ok());
}

#[test]
fn only_the_actual_first_kernel_root_boot_and_initrd_count() {
    let cfg = menu(BORE, "linux-lts");
    for (from, to) in [
        ("set default=\"0\"", "set default=\"1>1\""),
        ("set default=\"0\"", "set default=\"${saved_entry}\""),
        ("--set=root BOOT", "--set=root OTHER"),
        ("root=UUID=ROOT", "root=UUID=OTHER"),
        ("root=UUID=ROOT", "root=UUID=ROOT root=UUID=OTHER"),
        ("root=UUID=ROOT", "root=UUID=ROOT rootfstype=xfs"),
        ("root=UUID=ROOT", "root=UUID=ROOT rootflags=subvol=@old"),
        ("linux\t/", "# linux\t/"),
        ("linux\t/", "echo linux\t/"),
        ("vmlinuz-linux-cachyos-bore ", "vmlinuz-linux-cachyos-bore-old "),
        ("initramfs-linux-cachyos-bore.img", "initramfs-linux-lts.img"),
        ("initrd\t", "echo initrd\t"),
        ("menuentry ", "submenu "),
    ] {
        assert!(check(&cfg.replacen(from, to, 1), "cachyos-bore").is_err(), "{from} → {to}");
    }
}

#[test]
fn luks_and_subvolume_must_match_the_installed_root() {
    let mut root = mount("ROOT", "btrfs");
    root.root = "/@".into();
    let boot = mount("BOOT", "vfat");
    let plan = InstallState::default();
    let check = |args| {
        check_menu(&menu(BORE, "linux-lts").replace("rw quiet", args), &plan, &root, &boot, Some("LUKS"))
    };
    assert!(check("rw rootflags=subvol=@ cryptdevice=UUID=LUKS:root").is_ok());
    assert!(check("rw rootflags=subvol=@home cryptdevice=UUID=LUKS:root").is_err());
    assert!(check("rw rootflags=subvol=@,subvol=@old cryptdevice=UUID=LUKS:root").is_err());
    assert!(check("rw rootflags=subvol=@ cryptdevice=UUID=OTHER:root").is_err());
    assert!(check("rw rootflags=subvol=@").is_err());
}

#[test]
fn fstab_matches_one_live_target_including_btrfs_root() {
    let efi = mount("729B-9F9A", "vfat");
    let line = "UUID=729B-9F9A\t/efi  vfat  rw,fmask=0177,dmask=0077 0 2\n";
    assert!(efi.matches_fstab(&format!("# {line}{line}"), "/efi"));
    assert!(!efi.matches_fstab(&line.repeat(2), "/efi"));
    for (from, to) in [
        ("729B", "0000"),
        ("/efi", "/boot"),
        ("vfat", "ext4"),
        ("rw", "noauto"),
        ("rw", "nofail"),
        ("rw", "ro"),
        ("0 2", "0 abc"),
    ] {
        assert!(!efi.matches_fstab(&line.replace(from, to), "/efi"));
    }
    let mut root = mount("ROOT", "btrfs");
    let top = "UUID=ROOT / btrfs rw,subvol=/ 0 0";
    assert!(root.matches_fstab(top, "/"));
    root.root = "/@".into();
    assert!(!root.matches_fstab(top, "/"));
    assert!(root.matches_fstab(&top.replace("subvol=/", "subvol=/@"), "/"));
    assert!(!root.matches_fstab(&top.replace("subvol=/", "subvol=/@,subvol=/@old"), "/"));
}

#[test]
fn grub_default_survives_regeneration() {
    let settings =
        "GRUB_DEFAULT=0\nGRUB_SAVEDEFAULT=false\nGRUB_TOP_LEVEL=\"/boot/vmlinuz-linux-cachyos-bore\"\n";
    assert!(pinned_kernel(settings, BORE));
    assert!(!pinned_kernel(settings, "linux"));
    assert!(!pinned_kernel(&settings.replace("=0", "=saved"), BORE));
    assert!(!pinned_kernel(&settings.replace("false", "true"), BORE));
    assert!(!pinned_kernel(&settings.replace("GRUB_TOP", "#GRUB_TOP"), BORE));
    assert!(!pinned_kernel(&format!("{settings}GRUB_DEFAULT=1\n"), BORE));
}

#[test]
fn stale_local_submenu_does_not_count_as_another_os() {
    let cfg = format!(
        "{HEADER}### BEGIN /etc/grub.d/10_linux ###\n{}submenu 'Secondary' {{\n{}}}\n\
        ### END /etc/grub.d/10_linux ###\n{}",
        entry(BORE),
        entry("linux-lts"),
        entry("linux")
    );
    assert!(check(&cfg, "cachyos-bore").is_err());
    assert!(check(&cfg, "cachyos-bore+lts").is_ok());
}

#[test]
fn firmware_entry_must_be_active_in_boot_order_and_match_the_esp() {
    let id = "129719c4-a833-4bf8-b841-c5f70d6c7fc6";
    let nvram = format!(
        "BootOrder: 000A,0002\nBoot0002* Windows Boot Manager\tHD(1,GPT,other,0x0,0x1)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi\n\
        Boot000A* GRUB\tHD(6,GPT,{id},0x600000,0x11e000)/\\EFI\\GRUB\\grubx64.efi\n"
    );
    assert_eq!(grub_position(&nvram, &id.to_ascii_uppercase()), Some(0));
    assert_eq!(grub_position(&nvram.replace("000A,0002", "0002,000A"), id), Some(1));
    assert_eq!(grub_position(&nvram.replace("000A,", ""), id), None);
    assert_eq!(grub_position(&nvram.replace("000A*", "000A "), id), None);
    assert_eq!(grub_position(&nvram.replace(id, "other"), id), None);
    assert_eq!(grub_position(&nvram.replace("grubx64.efi", "bootmgfw.efi"), id), None);
    assert_eq!(grub_position(&nvram.replace(&format!("GPT,{id}"), "MBR,0xabcde012"), "abcde012-06"), Some(0));
}

#[test]
fn initramfs_detects_wrong_release_missing_init_and_missing_unlock_tool() {
    let image = "init\nusr/lib/modules/7.3.9-1-cachyos-bore/modules.dep.bin\n";
    let release = "7.3.9-1-cachyos-bore";
    assert!(initramfs_ok(image, release, false));
    assert!(!initramfs_ok(image, release, true));
    assert!(initramfs_ok(&format!("{image}usr/bin/cryptsetup\n"), release, true));
    assert!(!initramfs_ok(image, "6.18.71-1-lts", false));
    assert!(!initramfs_ok(&image.replace("init\n", ""), release, false));
    assert!(!initramfs_ok("init\n", release, false));
    assert!(!initramfs_ok(&format!("{image}usr/lib/modules/6.18.71-1-lts/"), release, false));
}
