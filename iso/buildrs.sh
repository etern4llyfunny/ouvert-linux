#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

if (( $# > 1 )); then
  echo "Использование: $0 [--prepare-only]" >&2
  exit 2
fi
case "${1:-}" in
  ''|--prepare-only) ;;
  *) echo "Использование: $0 [--prepare-only]" >&2; exit 2 ;;
esac
OUT_DIR="${OUT_DIR:-out}"
BIN="../installer-rs/target/release/ouvert-installer"

RUN_AS=()
if [[ ${EUID} -eq 0 && -n "${SUDO_USER:-}" ]]; then
  RUN_AS=(sudo -u "${SUDO_USER}" -H)
fi
if [[ ${EUID} -eq 0 && ${#RUN_AS[@]} -eq 0 ]]; then
  echo "Запусти скрипт от обычного пользователя или через sudo (сборка пакетов от root запрещена)." >&2
  exit 1
fi
STAGING_DIR="$(mktemp -d /var/tmp/ouvert-rs.XXXXXXXX)"
PROFILE_DIR="${STAGING_DIR}/profile"
echo "== Временный каталог: ${STAGING_DIR} =="

# 1. Сборка релизного бинарника Rust-установщика
# Если скрипт запущен через sudo, собираем от исходного пользователя,
# чтобы не оставлять файлы root внутри installer-rs/target.
echo "== Сборка installer-rs (release) =="
"${RUN_AS[@]}" cargo build --release --locked --manifest-path ../installer-rs/Cargo.toml

if [[ ! -x "${BIN}" ]]; then
  echo "Ошибка: бинарник не найден или не исполняемый: ${BIN}" >&2
  exit 1
fi

# 2. Берём тот же бинарный пакет, что публикуется в pacman-rust.
# Локальная сборка с тем же pkgver-pkgrel даёт другую сумму в кэше pacman.
# Зафиксированный тег доступен и после обновления скользящего канала.
PLUME_TAG="v0.1.0-beta2-5-rust"
PLUME_FILE="plume-0.1.0beta2-5-x86_64.pkg.tar.zst"
PLUME_SHA256="776d2b2694b7373bd74d046bdeca462d99943ae669f2e362ead008fb879b79f2"
PLUME_PKG="${STAGING_DIR}/${PLUME_FILE}"
echo "== Plume Rust: ${PLUME_TAG} =="
if [[ -n "${PLUME_PACKAGE:-}" ]]; then
  cp -- "${PLUME_PACKAGE}" "${PLUME_PKG}"
else
  curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 3 --connect-timeout 15 --max-time 180 --output "${PLUME_PKG}" \
    "https://github.com/etern4llyfunny/plume/releases/download/${PLUME_TAG}/${PLUME_FILE}"
fi
printf '%s  %s\n' "${PLUME_SHA256}" "${PLUME_PKG}" | sha256sum --check --strict
bsdtar -tf "${PLUME_PKG}" | grep -Fx 'usr/bin/plume-session'
bsdtar -tf "${PLUME_PKG}" | grep -Fx 'usr/share/wayland-sessions/plume.desktop'

# 3. Временная копия профиля (не трогаем iso/profile/ и основной build.sh)
echo "== Подготовка временного профиля: ${PROFILE_DIR} =="
mkdir "${PROFILE_DIR}"
rsync -a \
  --exclude 'airootfs/opt/ouvert-installer' \
  --exclude 'airootfs/opt/ouvert-repo' \
  --exclude '*.p[0-9]*bak*' \
  --exclude '*.bak' --exclude '*~' \
  profile/ "${PROFILE_DIR}/"

# 4. Rust-установщик
mkdir -p "${PROFILE_DIR}/airootfs/opt/ouvert-installer"
install -m 755 "${BIN}" "${PROFILE_DIR}/airootfs/opt/ouvert-installer/ouvert-installer"

# 5. Локальный репозиторий ouvert + временный пакет plume
REPO_DIR="${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64"
mkdir -p "${REPO_DIR}"
rsync -a --exclude 'plume-*.pkg.tar.*' --include '*.pkg.tar.zst' --include '*.pkg.tar.zst.sig' \
  --exclude '*' ../repo/x86_64/ "${REPO_DIR}/"
cp "${PLUME_PKG}" "${REPO_DIR}/"
repo-add "${REPO_DIR}/ouvert.db.tar.gz" "${REPO_DIR}"/*.pkg.tar.zst
# Эти пакеты нужны archinstall из /opt в Live. В сборку базовой системы
# не передаём репозиторий без обязательной подписи и абсолютный путь хоста.
sed -i '/^\[ouvert\]$/,/^\[/{ /^\[ouvert\]$/d; /^\[/!d; }' "${PROFILE_DIR}/pacman.conf"
# Для лимита 2 ГиБ на файл релиза исключаем дубликаты байткода python -O/-OO
# и часть документации только из Live. Сохраняем man и лицензии.
sed -i '/^\[options\]$/a NoExtract = usr/lib/python*/__pycache__/*.opt-*.pyc usr/share/doc/*/ChangeLog* usr/share/doc/*/NEWS* usr/share/doc/*/html/*' "${PROFILE_DIR}/pacman.conf"
pacman-conf --config "${PROFILE_DIR}/pacman.conf" --repo-list

echo "== Репо в ISO: =="
find "${PROFILE_DIR}/airootfs/opt/ouvert-repo/x86_64" -maxdepth 1 -name '*.pkg.tar.zst' | wc -l | xargs echo "пакетов:"
du -sh "${PROFILE_DIR}/airootfs/opt/ouvert-repo/"

# 6. Пакеты: убираем pyside6/qt6-wayland, добавляем gtk4
sed -i -e '/^pyside6$/d' -e '/^qt6-wayland$/d' "${PROFILE_DIR}/packages.x86_64"
grep -qx 'gtk4' "${PROFILE_DIR}/packages.x86_64" || echo 'gtk4' >> "${PROFILE_DIR}/packages.x86_64"

# 7. Имя ISO и права на бинарник в profiledef.sh
sed -i 's/^iso_name="ouvert"$/iso_name="ouvert-rs"/' "${PROFILE_DIR}/profiledef.sh"
sed -i 's/^iso_version="\([0-9.]*\)"$/iso_version="\1-rs.1"/' "${PROFILE_DIR}/profiledef.sh"
sed -i '/^file_permissions=(/a\  ["/opt/ouvert-installer/ouvert-installer"]="0:0:755"' "${PROFILE_DIR}/profiledef.sh"

# 8. Автозапуск Rust-установщика на tty1 (с fallback на pixman + cairo)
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

# 9. Сборка ISO
if [[ ${1:-} == --prepare-only ]]; then
  echo "== Профиль подготовлен: ${PROFILE_DIR} =="
  exit 0
fi
echo "== Запуск mkarchiso =="
mkdir -p "${OUT_DIR}"
WORK_DIR="$(sudo mktemp -d /var/tmp/ouvert-work-rs.XXXXXXXX)"
BUILD_OUT="$(mktemp -d "${OUT_DIR}/.ouvert-rs.XXXXXXXX")"
sudo mkarchiso -r -v -w "${WORK_DIR}" -o "${BUILD_OUT}" "${PROFILE_DIR}"
for image in "${BUILD_OUT}"/*.iso; do
  name="${image##*/}"
  if [[ -e "${OUT_DIR}/${name}" || -e "${OUT_DIR}/${name}.sha256" ]]; then
    name="${name%.iso}-${BUILD_OUT##*.}.iso"
  fi
  # Жёсткая ссылка не заменит чужой образ даже при двух параллельных сборках.
  sudo ln -- "${image}" "${OUT_DIR}/${name}"
  sudo unlink -- "${image}"
  (cd "${OUT_DIR}" && set -C && sha256sum -- "${name}" > "${name}.sha256")
  echo "== Готово: ${OUT_DIR}/${name} =="
done
rmdir -- "${BUILD_OUT}"
rm -rf -- "${STAGING_DIR}"
