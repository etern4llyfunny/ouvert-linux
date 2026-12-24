use crate::state::Lang;

pub fn tr<'a>(lang: Lang, key: &'a str) -> &'a str {
    let (ru, en) = match key {
        "app_title" => ("Программа установки Ouvert Linux", "Ouvert Linux Installer"),
        "back" => ("Назад", "Back"),
        "next" => ("Далее", "Next"),
        "install" => ("Установить", "Install"),
        "step" => ("Шаг", "Step"),
        "ok" => ("ОК", "OK"),
        "cancel" => ("Отмена", "Cancel"),

        // --- закрытие окна (Патч 62) ---
        "close_ask" => (
            "Выйти из установщика? Система не будет установлена.",
            "Quit the installer? The system will not be installed.",
        ),
        "close_yes" => ("Выйти", "Quit"),
        "close_busy" => (
            "Идёт установка — закрыть установщик сейчас нельзя.\nПрерванная установка оставит диск наполовину размеченным.",
            "Installation is running — the installer cannot be closed now.\nAn interrupted install leaves the disk half-partitioned.",
        ),

        "welcome_title" => (
            "Добро пожаловать в программу установки Ouvert Linux!",
            "Welcome to the Ouvert Linux installer!",
        ),
        "welcome_text" => (
            "Несколько простых шагов — и система готова.\nВыберите язык установки:",
            "A few simple steps and your system is ready.\nChoose the installer language:",
        ),

        "network_title" => ("Подключение к интернету", "Internet connection"),
        "net_type" => ("Как подключиться?", "How do you connect?"),
        "net_wired" => ("Проводное (кабель)", "Wired (cable)"),
        "net_wifi" => ("Wi-Fi", "Wi-Fi"),
        "net_check" => ("Проверить", "Check"),
        "net_checking" => ("Проверка соединения…", "Checking connection…"),
        "net_ok_msg" => ("Интернет есть, можно продолжать.", "Internet is up, you can continue."),
        "net_ok_via_other" => (
            "Wi-Fi адаптеров не найдено, но интернет есть (другое подключение). Можно продолжать.",
            "No Wi-Fi adapters found, but internet is up (another connection). You can continue.",
        ),
        "net_fail" => (
            "Нет соединения. Проверьте кабель или подключитесь к Wi-Fi.",
            "No connection. Check the cable or connect to Wi-Fi.",
        ),
        "net_iface" => ("Wi-Fi адаптер", "Wi-Fi adapter"),
        "net_no_iface" => ("Wi-Fi адаптеров не найдено.", "No Wi-Fi adapters found."),
        "net_ssid" => ("Сеть", "Network"),
        "net_scan" => ("Сканировать", "Scan"),
        "net_pass" => ("Пароль сети", "Network password"),
        "net_connect" => ("Подключиться", "Connect"),
        "net_connecting" => ("Подключение…", "Connecting…"),
        "net_connect_failed" => (
            "Не удалось подключиться к Wi-Fi. Проверьте пароль и выбранную сеть.",
            "Wi-Fi connection failed. Check the password and the selected network.",
        ),
        "net_no_networks" => (
            "Открытые сети и сети с паролем не найдены. Повторите сканирование.",
            "No open or personal Wi-Fi networks found. Try scanning again.",
        ),
        "wifi_transfer_failed" => (
            "Не удалось перенести Wi-Fi. Подключитесь заново после перезагрузки.",
            "Wi-Fi settings could not be transferred. Reconnect after reboot.",
        ),
        "net_host_only" => (
            "Wi-Fi доступен только при запуске с ISO.",
            "Wi-Fi is only available when running from the ISO.",
        ),
        "err_no_net" => (
            "Сначала подключитесь к интернету — без него установка не пройдёт.",
            "Connect to the internet first — installation needs it.",
        ),

        "tz_title" => ("Регион и время", "Region & time"),
        "region_title" => ("Регион, время и клавиатура", "Region, time & keyboard"),
        "kb_label" => ("Раскладка", "Keyboard layout"),
        "kb_console" => ("В консоли (TTY)", "In console (TTY)"),
        "kb_note_single" => (
            "Одна раскладка везде: и в графике, и в консоли.",
            "One layout everywhere: desktop and console.",
        ),
        "tz_region" => ("Регион", "Region"),
        "tz_city" => ("Город", "City"),
        "tz_pick_region" => ("Выберите регион", "Select region"),
        "tz_pick_city" => ("Выберите город", "Select city"),
        "err_no_tz" => ("Выберите регион и город.", "Select region and city."),
        "kb_layout1" => ("Раскладка 1", "Layout 1"),
        "kb_layout2" => ("Раскладка 2", "Layout 2"),
        "kb_none" => ("Нет", "None"),
        "kb_toggle" => ("Переключение", "Switch shortcut"),

        "disk_title" => ("Куда установить систему?", "Where do we install?"),
        "disk_warn" => (
            "Что делать с диском — выберете на следующем шаге.",
            "What to do with the disk is decided on the next step.",
        ),
        "refresh" => ("Обновить", "Refresh"),
        "no_disks" => (
            "Диски не найдены. Подключите диск и нажмите «Обновить».",
            "No disks found. Attach a disk and press Refresh.",
        ),

        // --- разметка ---
        "part_title" => ("Разметка диска", "Disk partitioning"),
        "part_mode_wipe" => ("Стереть диск", "Erase disk"),
        "part_mode_manual" => ("Вручную", "Manual"),
        "part_fs" => ("Файловая система", "Filesystem"),
        "part_subvols" => (
            "Сабволюмы btrfs (@, @home, @log, @pkg) — нужны для снапшотов",
            "Btrfs subvolumes (@, @home, @log, @pkg) — needed for snapshots",
        ),
        "part_compress" => ("Сжатие zstd", "zstd compression"),
        "part_sep_home" => ("Отдельный раздел /home", "Separate /home partition"),
        "part_root_size" => ("Размер корня", "Root size"),
        "part_luks" => ("Шифровать диск (LUKS)", "Encrypt disk (LUKS)"),
        "part_luks_pass" => ("Пароль шифрования", "Encryption password"),
        "part_luks_pass2" => ("Повтор пароля", "Repeat password"),
        "part_luks_note" => (
            "Пароль спрашивается при каждой загрузке, ДО входа в систему.\nЗабудете — данные не восстановить никак.",
            "The password is asked at every boot, before login.\nIf you forget it, the data is gone for good.",
        ),
        "part_manual_hint" => (
            "Назначьте / и /boot. Для /boot на ext4 в UEFI нужен отдельный /efi на FAT32.\nДаже без форматирования установщик обновит файлы загрузки.",
            "Assign / and /boot. For ext4 /boot in UEFI mode, assign a separate FAT32 /efi.\nBoot files will be updated even without formatting.",
        ),
        "part_no_parts" => (
            "На диске нет разделов. Создайте их кнопкой «Изменить разделы…» или выберите «Стереть диск».",
            "No partitions on this disk. Create them with “Edit partitions…” or pick “Erase disk”.",
        ),
        "part_col_format" => ("Форматировать", "Format"),
        "part_mount_none" => ("— не трогать", "— leave alone"),
        "part_wipe_warn" => ("БУДЕТ СТЁРТО ВСЁ на диске", "EVERYTHING will be erased on"),
        "part_summary" => ("Что будет сделано:", "What will happen:"),
        "part_will_format" => ("форматировать", "format"),
        "part_will_keep" => ("сохранить", "keep"),
        "part_label" => ("Разметка", "Partitioning"),
        "part_count" => ("разд.", "part."),
        "part_subvols_short" => ("сабволюмы", "subvolumes"),

        // --- редактор разделов ---
        "part_edit_btn" => ("Изменить разделы…", "Edit partitions…"),
        "pe_hint" => (
            "Что уже есть на диске. Красным помечено то, что удалять нельзя:\nзагрузчик Windows, служебные разделы и разделы восстановления.\nВыберите строку — снизу будет написано, что с ней можно сделать.",
            "What is already on the disk. Red marks what must not be deleted:\nthe Windows bootloader, service and recovery partitions.\nSelect a row — the line below tells you what you can do with it.",
        ),
        "pe_col_num" => ("№", "#"),
        "pe_col_start" => ("Начало", "Start"),
        "pe_col_size" => ("Размер", "Size"),
        "pe_col_fs" => ("ФС", "FS"),
        "pe_col_name" => ("Метка", "Label"),
        "pe_col_flags" => ("Флаги", "Flags"),
        "pe_col_what" => ("Что это", "What it is"),
        "pe_delete" => ("Удалить раздел", "Delete partition"),
        "pe_create" => ("Создать раздел", "Create partition"),
        "pe_close" => ("Закрыть", "Close"),
        "pe_select" => (
            "Выберите строку — снизу появится, можно ли её удалить.",
            "Select a row — the line below shows whether it can be deleted.",
        ),
        "pe_can_delete" => ("Этот раздел удалить можно.", "This partition can be deleted."),
        "pe_no_data" => (
            "Не удалось прочитать таблицу разделов.\nОбычно это нехватка прав: parted требует root.",
            "Could not read the partition table.\nUsually a permissions issue: parted needs root.",
        ),
        "pe_mklabel_btn" => ("Создать таблицу разделов", "Create partition table"),
        "pe_hint_nolabel" => (
            "На диске не распознана таблица разделов.\nЕё надо создать один раз, после этого можно будет добавлять разделы.",
            "No partition table was recognized on the disk.\nCreate it once, then you can add partitions.",
        ),
        "pe_hint_empty" => (
            "Таблица разделов есть, разделов пока нет.\nВыберите строку со свободным местом и нажмите «Создать раздел».",
            "The partition table exists, there are no partitions yet.\nSelect the free space row and press “Create partition”.",
        ),
        "pe_mklabel_title" => ("Создать таблицу разделов?", "Create partition table?"),
        "pe_mklabel_yes" => ("Создать", "Create"),
        "pe_hint_nolabel_fs" => (
            "На этом диске нет таблицы разделов: файловая система записана прямо на устройство.\nТак бывает у флешек и внешних дисков. Разделов тут нет и не будет, пока не создана таблица.",
            "This disk has no partition table: the filesystem is written straight onto the device.\nCommon for flash drives and external disks. It has no partitions and cannot have any until a table is created.",
        ),
        "pe_pick_part" => ("Сначала выберите раздел в таблице.", "Select a partition first."),
        "pe_pick_free" => (
            "Сначала выберите свободное место (бирюзовая строка).",
            "Select free space first (the teal row).",
        ),
        "pe_can_create" => ("Здесь можно создать раздел.", "You can create a partition here."),
        "pe_confirm_title" => ("Удалить раздел?", "Delete partition?"),
        "pe_confirm_yes" => ("Да, удалить", "Yes, delete"),
        "pe_cancel" => ("Отмена", "Cancel"),
        "pe_err_title" => ("Не получилось", "Failed"),
        "pe_busy" => ("Выполняется, подождите…", "Working, please wait…"),
        "pe_new_title" => ("Создать раздел", "Create partition"),
        "pe_new_size" => ("Размер", "Size"),
        "pe_new_size_ph" => (
            "например 40G — или оставьте пустым, чтобы занять всё",
            "e.g. 40G — or leave empty to use all of it",
        ),
        "pe_new_fs" => ("Файловая система", "File system"),
        "pe_new_fs_none" => ("Не создавать (пустой раздел)", "None (empty partition)"),
        "pe_new_ok" => ("Создать", "Create"),
        "pe_new_note" => (
            "Точку монтирования назначите на предыдущем экране.\nДля раздела EFI выберите fat32 — флаг загрузки поставится сам.",
            "Mount points are assigned on the previous screen.\nFor an EFI partition pick fat32 — the boot flag is set automatically.",
        ),

        // --- пользователь ---
        "user_title" => ("Создание пользователя", "Create your user"),
        "username" => ("Имя пользователя", "Username"),
        "password" => ("Пароль", "Password"),
        "password2" => ("Повтор пароля", "Repeat password"),
        "root_password" => ("Пароль root (необязательно)", "Root password (optional)"),
        "root_password2" => ("Повтор пароля root", "Repeat root password"),
        "root_password_note" => (
            "Оставьте пустым, чтобы root остался заблокирован. Для администрирования используйте sudo.",
            "Leave blank to keep root locked. Use sudo for administration.",
        ),
        "root_password_status" => ("Учётная запись root", "Root account"),
        "root_password_set" => ("Пароль задан", "Password set"),
        "root_password_locked" => ("Заблокирована", "Locked"),
        "hostname" => ("Имя компьютера", "Hostname"),

        // --- окружение и видеодрайвер ---
        "desktop_title" => ("Выбор рабочего окружения", "Choose your desktop"),
        "de_group" => ("Рабочие столы", "Desktop environments"),
        "wm_group" => ("Оконные менеджеры (для продвинутых)", "Window managers (advanced)"),
        "no_desktop" => (
            "Без окружения (только консоль / TTY)",
            "No desktop (console / TTY only)",
        ),
        "no_desktop_summary" => ("Без окружения (TTY)", "No desktop (TTY)"),
        "no_desktop_confirm_title" => (
            "Установка без окружения",
            "Install without a desktop",
        ),
        "no_desktop_confirm_text" => (
            "Графическое окружение установлено не будет — после перезагрузки откроется только текстовая консоль (TTY).\n\nПродолжить?",
            "No graphical desktop will be installed — after reboot you will only get a text console (TTY).\n\nContinue?",
        ),
        "no_desktop_confirm_yes" => ("Да, без окружения", "Yes, console only"),
        "gfx_title" => ("Видеодрайвер", "Graphics driver"),
        "gfx_hint" => (
            "Не уверены — оставьте «Все открытые драйверы».\nNvidia GTX 16xx / RTX — выберите «открытый модуль ядра».\nДля виртуальной машины подойдут «Все открытые драйверы» или «VirtualBox».",
            "Not sure — keep “All open-source”.\nNvidia GTX 16xx / RTX — pick “open kernel module”.\nIn a VM, “All open-source” or “VirtualBox” both work.",
        ),
        "gfx_nvidia_detected" => (
            "⚠ Обнаружена видеокарта NVIDIA. Для GTX 16xx / RTX (Turing и новее) выберите «Nvidia (открытый модуль ядра, Turing и новее)». Для более старых карт — «nouveau».",
            "⚠ NVIDIA GPU detected. For GTX 16xx / RTX (Turing+), select “Nvidia (open kernel module for newer GPUs, Turing+)”. For older cards, choose “nouveau”.",
        ),
        "All open-source" => ("Все открытые драйверы", "All open-source"),
        "AMD / ATI (open-source)" => ("AMD / ATI (открытый)", "AMD / ATI (open-source)"),
        "Intel (open-source)" => ("Intel (открытый)", "Intel (open-source)"),
        "Nvidia (open kernel module for newer GPUs, Turing+)" => (
            "Nvidia (открытый модуль ядра, Turing и новее)",
            "Nvidia (open kernel module for newer GPUs, Turing+)",
        ),
        "Nvidia (open-source nouveau driver)" => (
            "Nvidia (открытый nouveau)",
            "Nvidia (open-source nouveau driver)",
        ),
        "VirtualBox (open-source)" => ("VirtualBox (открытый)", "VirtualBox (open-source)"),

        // --- программы ---
        "sw_title" => ("Программы", "Software"),
        "sw_browser" => ("Браузер", "Browser"),
        "sw_editor" => ("Текстовый редактор", "Text editor"),
        "sw_gaming" => ("Игры", "Gaming"),
        "sw_protonup" => ("Установить ProtonUp-Qt", "Install ProtonUp-Qt"),
        "sw_protonup_hint" => (
            "Удобная утилита для установки GE-Proton — помогает запускать Windows-игры в Steam и Lutris.",
            "Easy tool to install GE-Proton — helps run Windows games in Steam and Lutris.",
        ),
        "sw_label" => ("Программы", "Software"),
        "sw_none" => ("Не устанавливать", "Do not install"),

        // --- ядро и репозитории ---
        "repo_title" => ("Дополнительные репозитории", "Additional repositories"),
        "adv_title" => ("Ядро и репозитории", "Kernel & repositories"),
        "kern_label" => ("Ядро Linux", "Linux kernel"),
        "kern_ouvert" => ("linux-cachyos-bore — CachyOS + BORE", "linux-cachyos-bore — CachyOS + BORE"),
        "kern_linux" => ("linux — ванильное арчевское", "linux — vanilla Arch"),
        "kern_both" => (
            "linux-cachyos-bore + lts — запасное в GRUB",
            "linux-cachyos-bore + lts — GRUB fallback",
        ),
        "kern_lts" => (
            "linux-lts — долгоживущее, для старого железа",
            "linux-lts — long-term, for older hardware",
        ),
        "kern_note" => (
            "Не уверены — оставьте linux-cachyos-bore. «+ lts» даёт второй пункт\nв меню загрузки: если основное ядро сломается, загрузитесь с запасного.",
            "Not sure — keep linux-cachyos-bore. “+ lts” adds a second\nboot menu entry: if the main kernel breaks, boot the fallback.",
        ),
        "kern_pkgs" => ("Пакеты", "Packages"),
        "repo_multilib_note" => (
            "multilib нужен для Steam и 32-битных игр — не выключайте без причины.",
            "multilib is required for Steam and 32-bit games — keep it on.",
        ),
        "repo_testing_warn" => (
            "testing-репозитории нестабильны, новичкам не рекомендуются.",
            "testing repositories are unstable, not recommended for beginners.",
        ),

        // --- сводка и ошибки ---
        "summary_title" => ("Сводка перед установкой", "Summary"),
        "lang_label" => ("Язык", "Language"),
        "desktop_label" => ("Окружение", "Desktop"),
        "disk_label" => ("Диск", "Disk"),
        "tz_label" => ("Часовой пояс", "Timezone"),
        "gfx_label" => ("Видеодрайвер", "GPU driver"),
        "repos_label" => ("Доп. репозитории", "Extra repos"),
        "plume_repo" => ("plume (Rust, без подписей)", "plume (Rust, unsigned)"),
        "not_set" => ("не задано", "not set"),

        "disk_changed" => (
            "Диск занят, отключён или разметка изменилась. Обновите список и проверьте выбор.",
            "The disk is busy, disconnected, or its layout changed. Refresh the list and check your selection.",
        ),
        "unsupported_table" => ("Нужна таблица разделов GPT или MBR.", "A GPT or MBR partition table is required."),
        "err_no_disk" => ("Выберите диск для установки.", "Select a disk to install to."),
        "err_no_desktop" => (
            "Выберите хотя бы одно рабочее окружение или оконный менеджер.",
            "Select at least one desktop environment or window manager.",
        ),
        "err_user" => ("Заполните имя пользователя и пароль.", "Fill in username and password."),
        "err_pass" => ("Пароли не совпадают.", "Passwords do not match."),
        "err_root_pass" => ("Пароли root не совпадают.", "Root passwords do not match."),
        "err_user_fmt" => (
            "Имя пользователя: только строчные латинские буквы, цифры, «_» и «-».\nНачинается с буквы или «_», длина до 32 символов.",
            "Username: lowercase Latin letters, digits, “_” and “-” only.\nStarts with a letter or “_”, up to 32 characters.",
        ),
        "err_host" => (
            "Имя компьютера: латинские буквы, цифры и «-», до 63 символов, без «-» в начале и в конце.",
            "Hostname: Latin letters, digits and “-”, up to 63 characters, not starting or ending with “-”.",
        ),
        "err_no_root" => (
            "Назначьте раздел под корень «/» — без него ставить некуда.",
            "Assign a partition to root “/” — there is nowhere to install otherwise.",
        ),
        "err_no_boot" => (
            "Назначьте раздел под «/boot» — без него не встанет загрузчик.",
            "Assign a partition to “/boot” — the bootloader needs it.",
        ),
        "err_dup_mount" => (
            "Одна точка монтирования назначена дважды.",
            "The same mountpoint is assigned twice.",
        ),
        "uefi_fat32" => (
            "Для UEFI выберите FAT32 для /boot или назначьте отдельный EFI-раздел FAT32 на /efi.",
            "UEFI needs a FAT32 /boot or a separate FAT32 EFI partition mounted at /efi.",
        ),
        "home_invalid" => (
            "Для /home нужна файловая система Linux, например ext4 или btrfs.",
            "/home needs a Linux filesystem such as ext4 or btrfs.",
        ),
        "swap_invalid" => (
            "Для подкачки выберите swap-раздел или разрешите форматирование.",
            "Choose a swap partition or allow formatting to use this partition for swap.",
        ),
        "root_small" => ("Для корня нужно хотя бы 8 ГиБ.", "Root requires at least 8 GiB."),
        "boot_small" => ("Для /boot нужно хотя бы 256 МиБ.", "/boot requires at least 256 MiB."),
        "boot_space" => ("Для /boot требуется свободного места минимум", "Minimum free space needed on /boot is"),
        "boot_conflict" => (
            "Этот путь мешает безопасно обновить загрузку. Сохраните указанный файл вне /boot или выберите другой раздел для /boot.",
            "This path conflicts with the new boot files. Back it up outside /boot or choose another /boot partition.",
        ),
        "boot_unverified" => (
            "Не удалось проверить /boot. Если на ext4 стоит флаг ESP, требуется существующий Linux /boot с GRUB и отдельный /efi на FAT32.",
            "Could not verify /boot. An ESP-marked ext4 partition must contain an existing Linux /boot with GRUB and have a separate FAT32 /efi.",
        ),
        "existing_root" => (
            "На разделе уже есть система или его не удалось проверить. Для / выберите пустой раздел. Перед форматированием сохраните нужные данные.",
            "The partition already contains a system or could not be checked. Choose an empty root partition. Back up your data before formatting.",
        ),
        "esp_space" => (
            "Не удалось подтвердить, что на EFI-разделе достаточно свободного места.",
            "Could not confirm enough free space on the EFI partition.",
        ),
        "protected_partition" => (
            "Назначение может повредить защищённый раздел. Для общей ESP используйте /efi без форматирования.",
            "This assignment may damage a protected partition. Use /efi without formatting for a shared ESP.",
        ),
        "mnt_busy" => (
            "В /mnt уже смонтирована другая система. Проверьте её перед установкой.",
            "Another system is mounted under /mnt. Check it before installing.",
        ),
        "err_disk_small" => (
            "Диск слишком мал: нужно минимум ~10 GiB.",
            "Disk is too small: about 10 GiB minimum is needed.",
        ),
        "err_root_size" => (
            "Корень слишком большой — под /home не остаётся места.",
            "Root is too large — no space left for /home.",
        ),
        "err_luks_empty" => ("Введите пароль шифрования.", "Enter the encryption password."),
        "err_luks_pass" => ("Пароли шифрования не совпадают.", "Encryption passwords do not match."),
        "warn_no_probe" => (
            "Не удалось проверить таблицу разделов. Запись заблокирована. Обновите список.",
            "Could not read the partition table. Writing is blocked. Refresh the list.",
        ),
        "not_live" => (
            "Действие доступно только в Live-системе Ouvert с правами root.",
            "This action is only available as root in the Ouvert live system.",
        ),

        // --- установка и питание ---
        "progress_title" => ("Установка", "Installing"),
        "progress_running" => (
            "Идёт установка. Обычно занимает 10–30 минут — не выключайте компьютер.",
            "Installing. Usually takes 10–30 minutes — do not power off.",
        ),
        "progress_elapsed" => ("Время установки", "Installation time"),
        "progress_done" => ("Готово! Установка завершена.", "Done! Installation complete."),
        "worker_stopped" => ("Процесс установки прервался.", "The installation process was interrupted."),
        "log_failed" => ("Не удалось создать журнал.", "Could not create the log."),
        "exit_code" => ("код возврата", "exit code"),
        "progress_fail" => ("Установка не удалась.", "Installation failed."),
        "progress_log" => ("Журнал в Live-системе", "Live system log"),
        "progress_fail_verify" => (
            "Установка не прошла итоговую проверку.",
            "Installation failed post-install verification.",
        ),
        "reboot" => ("Перезагрузить", "Reboot"),
        "power_tip" => (
            "Питание: перезагрузить или выключить",
            "Power: reboot or shut down",
        ),
        "power_off" => ("Выключить", "Shut down"),
        "power_busy" => (
            "Идёт установка. Если прервать её сейчас, диск останется\nнаполовину размеченным, и установку придётся начать заново.",
            "Installation is running. Interrupting it now leaves the disk\nhalf-partitioned, and the installation will have to start over.",
        ),
        "power_anyway" => ("Всё равно прервать", "Interrupt anyway"),
        "wipe_yes" => ("Стереть и установить", "Erase and install"),
        "fmt_yes" => ("Форматировать и установить", "Format and install"),
        "manual_confirm" => (
            "Установка запишет системные файлы и загрузчик на выбранные разделы. Файлы с теми же именами могут быть заменены. Продолжить?",
            "The installer will write system files and a bootloader to the selected partitions. Existing files with the same names may be replaced. Continue?",
        ),
        "saver" => ("Заставка", "Screensaver"),

        "stage_prepare" => ("Подготовка…", "Preparing…"),
        "stage_mirrors" => ("Подбор свежих зеркал…", "Ranking fresh mirrors…"),
        "stage_verify" => ("Проверка ядра и драйверов…", "Verifying kernel and drivers…"),
        "stage_db" => ("Обновление базы пакетов…", "Refreshing package database…"),
        "stage_disk" => ("Разметка диска…", "Partitioning the disk…"),
        "stage_fstab" => ("Запись fstab…", "Writing fstab…"),
        "stage_sync" => ("Сброс данных на диск…", "Syncing to disk…"),
        "stage_hooks" => ("Выполнение системных хуков…", "Running system hooks…"),
        "stage_config" => ("Настройка системы…", "Configuring system…"),

        _ => return key,
    };
    match lang {
        Lang::Ru => ru,
        Lang::En => en,
    }
}
