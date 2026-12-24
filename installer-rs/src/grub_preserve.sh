# Вызывается в chroot только при сохранении /boot.
# В список попадают конкретные старые файлы. Не подставляем имена с диска в код.
manifest=$(mktemp)
for image in /boot/vmlinuz-* /boot/kernel-*; do
    case "$image" in @SELECTED@|*.sig|*.rpmsave|*.rpmnew|*.dpkg-*) continue ;; esac
    [ -f "$image" ] || continue
    sha256sum -- "$image" >> "$manifest"
done
if [ -s "$manifest" ]; then
    install -D -m 0644 "$manifest" /etc/ouvert/grub/previous-images
    mkdir -p /etc/default/grub.d
    cat > /etc/ouvert/grub/grub-mkconfig_lib <<'OUVERT_LIB'
# Сразу возвращаем штатный каталог для всех генераторов, включая os-prober.
pkgdatadir=/usr/share/grub
. "$pkgdatadir/grub-mkconfig_lib"
case "$0" in
    */10_linux)
        # Проверку GRUB сохраняем в отдельном процессе. Исключаем только
        # прежний образ без установленного в этой ОС ядра той же версии.
        grub_file_is_not_garbage() (
            unset -f grub_file_is_not_garbage
            . /usr/share/grub/grub-mkconfig_lib
            grub_file_is_not_garbage "$1" || exit 1
            if grep -Fxq -- "$(sha256sum -- "$1")" /etc/ouvert/grub/previous-images; then
                for pkg in /usr/lib/modules/*/pkgbase; do
                    [ -f "$pkg" ] || continue
                    if [ "$1" = "/boot/vmlinuz-$(cat "$pkg")" ] && cmp -s -- "$1" "${pkg%/*}/vmlinuz"; then
                        exit 0
                    fi
                done
                exit 1
            fi
        )
        ;;
esac
OUVERT_LIB
    cat > /etc/default/grub.d/60-ouvert-kernels.cfg <<'OUVERT_CFG'
# Дополняем сканирование ядер, сохраняя пакетные файлы GRUB.
if [ "${pkgdatadir:-}" = /usr/share/grub ] && [ -r /etc/ouvert/grub/grub-mkconfig_lib ]; then
    export pkgdatadir=/etc/ouvert/grub
fi
OUVERT_CFG
fi
rm -- "$manifest"
