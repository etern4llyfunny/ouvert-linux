#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

PROFILE_DIR="/tmp/archiso-profile-rs"
WORK_DIR="/tmp/archiso-work-rs"
PLUME_BUILD_DIR="/tmp/plume-pkg-rs"
OUT_DIR="out"
BIN="../installer-rs/target/release/ouvert-installer"

RUN_AS=()
USER_HOME="${HOME}"
if [[ ${EUID} -eq 0 && -n "${SUDO_USER:-}" ]]; then
  RUN_AS=(sudo -u "${SUDO_USER}" -H)
  USER_HOME="$(getent passwd "${SUDO_USER}" | cut -d: -f6)"
fi
PLUME_DIR="${PLUME_DIR:-${USER_HOME}/plume}"

# 1. Сборка релизного бинарника Rust-установщика
# Если скрипт запущен через sudo, собираем от исходного пользователя,
# чтобы не оставлять файлы root внутри installer-rs/target.
echo "== Сборка installer-rs (release) =="
"${RUN_AS[@]}" cargo build --release --manifest-path ../installer-rs/Cargo.toml

if [[ ! -x "${BIN}" ]]; then
  echo "Ошибка: бинарник не найден или не исполняемый: ${BIN}" >&2
  exit 1
fi

# 2. Сборка пакета plume из актуального HEAD ~/plume
echo "== Сборка пакета plume из ${PLUME_DIR} =="
if [[ ! -d "${PLUME_DIR}/.git" || ! -f "${PLUME_DIR}/PKGBUILD" ]]; then
  echo "Ошибка: не найден git-репозиторий Plume с PKGBUILD: ${PLUME_DIR}" >&2
  exit 1
fi
if ! pkg-config --exists 'vte-2.91-gtk4 >= 0.78'; then
  echo "Ошибка: для сборки plume на хосте нужен пакет vte4 (установи: sudo pacman -S vte4)" >&2
  exit 1
fi
rm -rf "${PLUME_BUILD_DIR}"
"${RUN_AS[@]}" mkdir -p "${PLUME_BUILD_DIR}/src"
"${RUN_AS[@]}" git -C "${PLUME_DIR}" archive --format=tar --prefix=plume-src/ HEAD \
  | "${RUN_AS[@]}" tar -xf - -C "${PLUME_BUILD_DIR}/src"
PLUME_SHA="$("${RUN_AS[@]}" git -C "${PLUME_DIR}" rev-parse --short HEAD)"
"${RUN_AS[@]}" cp "${PLUME_DIR}/PKGBUILD" "${PLUME_BUILD_DIR}/PKGBUILD"
"${RUN_AS[@]}" sed -i \
  -e "s/^pkgver=.*/pkgver=0.1.0beta1.g${PLUME_SHA}/" \
  -e "s/^pkgrel=.*/pkgrel=1/" \
  -e "s/^source=.*/source=()/" \
  -e "s/^sha256sums=.*/sha256sums=()/" \
  -e 's|cd "${srcdir}/${pkgname}-${_tag#v}"|cd "${srcdir}/plume-src"|g' \
  "${PLUME_BUILD_DIR}/PKGBUILD"
(
  cd "${PLUME_BUILD_DIR}"
  "${RUN_AS[@]}" env PKGDEST="${PLUME_BUILD_DIR}" makepkg -f --skipinteg --nodeps --noextract
)
PLUME_PKG="$(find "${PLUME_BUILD_DIR}" -maxdepth 1 -name 'plume-[0-9]*.pkg.tar.zst' | head -n 1)"
if [[ -z "${PLUME_PKG}" ]]; then
  echo "Ошибка: собранный пакет plume не найден в ${PLUME_BUILD_DIR}" >&2
  exit 1
fi

# 3. Временная копия профиля (не трогаем iso/profile/ и основной build.sh)
echo "== Подготовка временного профиля: ${PROFILE_DIR} =="
sudo rm -rf "${PROFILE_DIR}" "${WORK_DIR}"
mkdir -p "${PROFILE_DIR}"
rsync -a --delete \
  --exclude 'airootfs/opt/ouvert-installer' \
  --exclude 'airootfs/opt/ouvert-repo' \
  profile/ "${PROFILE_DIR}/"

# 4. Rust-установщик
mkdir -p "${PROFILE_DIR}/airootfs/opt/ouvert-installer"
install -m 755 "${BIN}" "${PROFILE_DIR}/airootfs/opt/ouvert-installer/ouvert-installer"

# 5. Локальный репозиторий ouvert + временный пакет plume
mkdir -p "${PROFILE_DIR}/airootfs/opt/ouvert-repo"
rsync -a --delete --exclude '*.old' ../repo/x86_64/ "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64/"
rm -f "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64"/plume-*.pkg.tar.zst
cp "${PLUME_PKG}" "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64/"
repo-add -R "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64/ouvert.db.tar.gz" \
  "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64/$(basename "${PLUME_PKG}")"

echo "== Репо в ISO: =="
find "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64" -maxdepth 1 -name '*.pkg.tar.zst' | wc -l | xargs echo "пакетов:"
du -sh "${PROFILE_DIR}/airootfs/opt/ouvert-repo/"

# 5. Пакеты: убираем pyside6/qt6-wayland, добавляем gtk4
sed -i -e '/^pyside6$/d' -e '/^qt6-wayland$/d' "${PROFILE_DIR}/packages.x86_64"
grep -qx 'gtk4' "${PROFILE_DIR}/packages.x86_64" || echo 'gtk4' >> "${PROFILE_DIR}/packages.x86_64"

# 6. Имя ISO и права на бинарник в profiledef.sh
sed -i 's/^iso_name="ouvert"$/iso_name="ouvert-rs"/' "${PROFILE_DIR}/profiledef.sh"
sed -i '/^)$/i\  ["/opt/ouvert-installer/ouvert-installer"]="0:0:755"' "${PROFILE_DIR}/profiledef.sh"

# 7. Автозапуск Rust-установщика на tty1 (с fallback на pixman + cairo)
cat > "${PROFILE_DIR}/airootfs/root/.zlogin" <<'EOF'
# fix for screen readers
if grep -Fqa 'accessibility=' /proc/cmdline &> /dev/null; then
    setopt SINGLE_LINE_ZLE
fi

~/.automated_script.sh
# Установщик (экспериментальный Rust/GTK4): tty1 запускает сам, с любого входа root — набрать `ouvert`
ouvert() {
  cage -s -- env GDK_BACKEND=wayland /opt/ouvert-installer/ouvert-installer && return
  echo ''
  echo '>>> Ouvert Linux (RS): GPU renderer failed. Restarting installer in software mode (pixman + cairo)...'
  sleep 3
  env WLR_RENDERER=pixman LIBGL_ALWAYS_SOFTWARE=1 cage -s -- env GDK_BACKEND=wayland GSK_RENDERER=cairo WLR_RENDERER=pixman /opt/ouvert-installer/ouvert-installer
}
if [[ $(tty) == /dev/tty1 ]]; then
  ouvert
fi
EOF

# 8. Сборка ISO
echo "== Запуск mkarchiso =="
mkdir -p "${OUT_DIR}"
sudo mkarchiso -v -w "${WORK_DIR}" -o "${OUT_DIR}" "${PROFILE_DIR}"
