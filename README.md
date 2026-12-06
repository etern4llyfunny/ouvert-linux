# Ouvert Linux

Дистрибутив на базе Arch Linux с собственным графическим установщиком.

Статус: бета. До версии 1.0 действует фриз фич, список блокеров релиза — в [RELEASE_BLOCKERS.md](RELEASE_BLOCKERS.md).

## Что внутри

- `installer/` — установщик на Python и PySide6, работает поверх archinstall
- `iso/` — профиль archiso и `build.sh` для сборки live-образа
- `pkgbuilds/` — исходники собственных пакетов (брендинг, keyring)
- `repo/` — база локального репозитория, из которого собирается ISO (сами пакеты в git не хранятся)

Установленная система получает обновления собственных пакетов из подписанного репозитория [ouvert-repo](https://github.com/etern4llyfunny/ouvert-repo). Ядро `linux-cachyos-bore` и его обновления поступают из репозитория CachyOS.

## Сборка

Нужен CachyOS с пакетами `archiso`, `cachyos-keyring` и `cachyos-mirrorlist`:

    cd iso && sudo ./build.sh

Сборка пока рассчитана на машину автора: путь к локальному репозиторию жёстко прописан в `iso/profile/pacman.conf`, а пакеты для него нужно собрать самостоятельно.

## Лицензия

GPL-3.0-or-later, текст — в [LICENSE](LICENSE).
