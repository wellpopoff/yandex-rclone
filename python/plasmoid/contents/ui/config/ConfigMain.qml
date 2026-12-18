/*
    Нативная страница настроек плазмоида «Яндекс.Диск (rclone)».

    Plasma показывает её в стандартном окне «Настроить…». Значения читаются
    из ~/.config/yandex-rclone/config.json через yandex-rclone-control и
    записываются туда же по кнопке «Применить/OK». KConfigXT не используется:
    единственный источник истины — config.json, который читает демон.
*/
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2

import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import org.kde.plasma.plasma5support as P5Support

KCM.SimpleKCM {
    id: root

    signal configurationChanged
    property bool unsavedChanges: false

    property bool loading: false
    property bool autostartInitial: false
    property bool dolphinInitial: false
    property bool applyingMenu: false
    property bool foldersLoading: false
    property string foldersError: ""
    property string configError: ""
    property bool updateChecking: false
    property string updateStatusText: ""
    property var cloudFolders: []
    property var pendingDeletes: []
    property string pendingUncheck: ""
    property var pickField: null

    readonly property var conflictValues: ["newer", "older", "larger", "smaller", "path1", "path2", "none"]
    readonly property var conflictLabels: [
        "Более новый файл",
        "Более старый файл",
        "Файл большего размера",
        "Файл меньшего размера",
        "Копия в облаке",
        "Локальная копия",
        "Не разрешать автоматически"
    ]
    readonly property var loserValues: ["delete", "num", "pathname"]
    readonly property var loserLabels: [
        "Удалить (в корзину Яндекса)",
        "Переименовать: файл.conflict1",
        "Переименовать с суффиксом"
    ]
    readonly property var renameStrategyValues: ["modtime", "hash"]
    readonly property var renameStrategyLabels: [
        "По времени изменения (быстро)",
        "По содержимому, md5 (медленно, читает все файлы)"
    ]

    readonly property string toolPath: {
        var url = Qt.resolvedUrl("../../tools/yandex-rclone-control").toString();
        if (url.indexOf("file://") === 0) {
            return url.substring(7);
        }
        if (url.indexOf("file:") === 0) {
            return url.substring(5);
        }
        return url;
    }
    readonly property string getConfigCmd: shellQuote(toolPath) + " get-config"
    readonly property string linkMenuStatusCmd: shellQuote(toolPath) + " link-menu status"
    readonly property string cloudFoldersCmd: shellQuote(toolPath) + " cloud-folders"
    readonly property string refreshFoldersCmd: shellQuote(toolPath) + " refresh-folders"
    readonly property string updateCheckCmd: shellQuote(toolPath) + " check-update --force"

    // ---------- служебное ----------

    function shellQuote(value) {
        return "'" + String(value).replace(/'/g, "'\\''") + "'";
    }

    function toolCommand(command, args) {
        var cmd = shellQuote(toolPath) + " " + command;
        if (args !== undefined && args !== null) {
            if (Array.isArray(args)) {
                for (var i = 0; i < args.length; ++i) {
                    cmd += " " + shellQuote(args[i]);
                }
            } else {
                cmd += " " + shellQuote(args);
            }
        }
        return cmd;
    }

    function runTool(command, args) {
        executable.connectSource(toolCommand(command, args));
    }

    function markDirty() {
        if (root.loading || root.applyingMenu) {
            return;
        }
        root.unsavedChanges = true;
        root.unsavedChangesChanged();
        root.configurationChanged();
    }

    function loadConfig() {
        root.loading = true;
        root.foldersLoading = true;
        root.configError = "";
        executable.connectSource(root.getConfigCmd);
        executable.connectSource(root.linkMenuStatusCmd);
        executable.connectSource(root.cloudFoldersCmd);
    }

    function checkUpdates() {
        if (root.updateChecking) {
            return;
        }
        root.updateChecking = true;
        root.updateStatusText = "Проверка обновлений…";
        executable.connectSource(root.updateCheckCmd);
    }

    function applyConfig(text) {
        var parsed;
        try {
            parsed = JSON.parse(text);
        } catch (error) {
            console.log("yandex-rclone: не удалось прочитать настройки:", error, text);
            root.loading = false;
            root.configError = "Не удалось прочитать настройки: " + String(error);
            return;
        }
        if (!parsed || !parsed.ok) {
            root.loading = false;
            root.configError = "Не удалось прочитать настройки";
            return;
        }
        root.configError = "";

        var cfg = parsed.config || {};
        root.autostartInitial = !!parsed.serviceEnabled;
        autostartCheck.checked = root.autostartInitial;

        intervalSpin.value = Math.max(1, Math.round((Number(cfg.intervalSeconds) || 1800) / 60));
        transfersSpin.value = Number(cfg.transfers) || 2;
        checkersSpin.value = Number(cfg.checkers) || 2;
        tpsSpin.value = Number(cfg.tpslimit) || 0;
        modifyWindowField.text = cfg.modifyWindow || "2s";
        bwlimitField.text = cfg.bwlimit || "";
        trackRenamesCheck.checked = cfg.trackRenames !== false;
        renameStrategyCombo.currentIndex = Math.max(0, root.renameStrategyValues.indexOf(cfg.trackRenamesStrategy || "modtime"));
        watchCheck.checked = cfg.watch !== false;
        watchDebounceSpin.value = Number(cfg.watchDebounceMs) || 3000;
        watchCooldownSpin.value = Number(cfg.watchCooldownSeconds) || 120;
        emptyDirsCheck.checked = cfg.createEmptyDirs !== false;
        deleteEmptyFoldersCheck.checked = cfg.deleteEmptyFolders === true;
        localRootField.text = cfg.localRoot || "";
        requireMountField.text = cfg.requireMount || "";
        folderTree.selectedFolders = cfg.folders || [];

        conflictCombo.currentIndex = Math.max(0, conflictValues.indexOf(cfg.conflictResolve || "none"));
        loserCombo.currentIndex = Math.max(0, loserValues.indexOf(cfg.conflictLoser || "pathname"));
        suffixField.text = cfg.conflictSuffix || "conflict";

        maxDeleteSpin.value = Number(cfg.maxDelete) || 0;
        maxDeleteSizeField.text = cfg.maxDeleteSize || "";
        maxLockField.text = cfg.maxLock || "2m";
        skipSpin.value = Number(cfg.skipAfterFailures) || 3;
        maxRunSpin.value = Number(cfg.maxRunMinutes) || 15;
        stallSpin.value = Number(cfg.stallMinutes) || 5;
        remoteField.text = cfg.remote || "yandex";
        remoteRootField.text = cfg.remoteRoot || "";

        var excludes = Array.isArray(cfg.excludes) ? cfg.excludes : [];
        excludesArea.text = excludes.join("\n");
        updateAutoCheckCheck.checked = cfg.updateAutoCheck !== false;

        var notify = cfg.notify || {};
        notifyDone.checked = notify.done !== false;
        notifyErrors.checked = notify.errors !== false;
        notifyConflicts.checked = notify.conflicts !== false;

        var links = cfg.links || {};
        linksEnabled.checked = links.enabled !== false;
        linksCopy.checked = links.copyToClipboard !== false;
        linksNotify.checked = links.notify !== false;
        linksUpload.checked = links.autoUpload !== false;
        linksRemoteField.text = links.remote || "";

        infoLabel.text = "rclone: " + (parsed.rclone || "не найден") + "\n"
            + "Настройки: " + (parsed.configPath || "") + "\n"
            + "Журнал: " + (parsed.logPath || "");

        root.loading = false;
    }

    // ---------- сохранение ----------

    function saveConfig() {
        var cfg = {
            folders: folderTree.selectedFolders,
            intervalSeconds: Math.round(intervalSpin.value) * 60,
            transfers: Math.round(transfersSpin.value),
            checkers: Math.round(checkersSpin.value),
            tpslimit: Math.round(tpsSpin.value),
            modifyWindow: modifyWindowField.text.trim() || "2s",
            bwlimit: bwlimitField.text.trim(),
            trackRenames: trackRenamesCheck.checked,
            trackRenamesStrategy: root.renameStrategyValues[renameStrategyCombo.currentIndex] || "modtime",
            watch: watchCheck.checked,
            watchDebounceMs: Math.round(watchDebounceSpin.value),
            watchCooldownSeconds: Math.round(watchCooldownSpin.value),
            createEmptyDirs: emptyDirsCheck.checked,
            deleteEmptyFolders: deleteEmptyFoldersCheck.checked,
            localRoot: localRootField.text.trim(),
            requireMount: requireMountField.text.trim(),
            conflictResolve: conflictValues[conflictCombo.currentIndex] || "none",
            conflictLoser: loserValues[loserCombo.currentIndex] || "pathname",
            conflictSuffix: suffixField.text.trim() || "conflict",
            maxDelete: Math.round(maxDeleteSpin.value),
            maxDeleteSize: maxDeleteSizeField.text.trim(),
            maxLock: maxLockField.text.trim(),
            skipAfterFailures: Math.round(skipSpin.value),
            maxRunMinutes: Math.round(maxRunSpin.value),
            stallMinutes: Math.round(stallSpin.value),
            remote: remoteField.text.trim() || "yandex",
            remoteRoot: remoteRootField.text.trim(),
            updateAutoCheck: updateAutoCheckCheck.checked,
            excludes: excludesArea.text.split("\n").map(function (line) {
                return line.trim();
            }).filter(function (line) {
                return line.length > 0;
            }),
            notify: {
                done: notifyDone.checked,
                errors: notifyErrors.checked,
                conflicts: notifyConflicts.checked
            },
            links: {
                enabled: linksEnabled.checked,
                copyToClipboard: linksCopy.checked,
                notify: linksNotify.checked,
                autoUpload: linksUpload.checked,
                remote: linksRemoteField.text.trim()
            }
        };

        var deletes = root.pendingDeletes.filter(function (del) {
            return !folderTree.selectedFolders.some(function (sel) {
                return sel === del
                    || String(sel).indexOf(del + "/") === 0
                    || String(del).indexOf(sel + "/") === 0;
            });
        });
        for (var d = 0; d < deletes.length; ++d) {
            root.runTool("set-folder", [deletes[d], "off-delete"]);
        }
        root.pendingDeletes = [];
        root.runTool("set-config", JSON.stringify(cfg));

        if (autostartCheck.checked !== root.autostartInitial) {
            root.runTool("autostart-bg", autostartCheck.checked ? "on" : "off");
            root.autostartInitial = autostartCheck.checked;
        }

        if (dolphinCheck.checked !== root.dolphinInitial) {
            root.runTool("link-menu", dolphinCheck.checked ? "on" : "off");
            root.dolphinInitial = dolphinCheck.checked;
        }

        root.unsavedChanges = false;
        root.unsavedChangesChanged();
    }

    // ---------- действия ----------

    function pickFolder(field) {
        root.pickField = field;
        root.runTool("pick-folder", field.text || "");
    }

    function addPatterns(patterns) {
        var existing = excludesArea.text.split("\n").map(function (line) {
            return line.trim();
        }).filter(function (line) {
            return line.length > 0;
        });
        for (var i = 0; i < patterns.length; ++i) {
            if (existing.indexOf(patterns[i]) < 0) {
                existing.push(patterns[i]);
            }
        }
        excludesArea.text = existing.join("\n");
        root.markDirty();
    }

    function requestResync() {
        root.runTool("resync");
    }

    // ---------- форма ----------

    ColumnLayout {
        id: tabsLayout
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            Layout.fillWidth: true
            visible: root.configError !== ""
            text: root.configError
            color: Kirigami.Theme.negativeTextColor
            wrapMode: Text.Wrap
        }

        QQC2.TabBar {
            id: tabBar
            Layout.fillWidth: true
            QQC2.TabButton { text: "Основное" }
            QQC2.TabButton { text: "Папки" }
            QQC2.TabButton { text: "Конфликты" }
            QQC2.TabButton { text: "Безопасность" }
            QQC2.TabButton { text: "Исключения" }
            QQC2.TabButton { text: "Ссылки" }
            QQC2.TabButton { text: "Уведомления" }
            QQC2.TabButton { text: "Служба" }
        }

        StackLayout {
            id: tabStack
            Layout.fillWidth: true
            currentIndex: tabBar.currentIndex

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.SpinBox {
                    id: intervalSpin
                    from: 1
                    to: 1440
                    stepSize: 1
                    Kirigami.FormData.label: "Интервал полной проверки, минут:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: transfersSpin
                    from: 1
                    to: 32
                    stepSize: 1
                    Kirigami.FormData.label: "Одновременных передач:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: checkersSpin
                    from: 1
                    to: 64
                    stepSize: 1
                    Kirigami.FormData.label: "Параллельных проверок:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: tpsSpin
                    from: 0
                    to: 50
                    stepSize: 1
                    Kirigami.FormData.label: "Запросов к API в секунду:"
                    onValueChanged: root.markDirty()
                }

                QQC2.TextField {
                    id: modifyWindowField
                    Kirigami.FormData.label: "Окно сравнения времени:"
                    placeholderText: "например 2s"
                    onTextChanged: root.markDirty()
                }

                QQC2.TextField {
                    id: bwlimitField
                    Kirigami.FormData.label: "Лимит скорости:"
                    placeholderText: "пусто = без лимита, например 10M"
                    onTextChanged: root.markDirty()
                }

                QQC2.CheckBox {
                    id: trackRenamesCheck
                    text: "Отслеживать переименования файлов и папок"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.ComboBox {
                    id: renameStrategyCombo
                    Layout.fillWidth: true
                    model: root.renameStrategyLabels
                    enabled: trackRenamesCheck.checked
                    Kirigami.FormData.label: "Стратегия переименований:"
                    onActivated: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    visible: trackRenamesCheck.checked
                        && root.renameStrategyValues[renameStrategyCombo.currentIndex] === "hash"
                    text: "hash перечитывает все файлы для md5 на каждом цикле — на HDD это сильно нагружает диск. Рекомендуется modtime."
                    color: Kirigami.Theme.negativeTextColor
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }

                QQC2.CheckBox {
                    id: watchCheck
                    text: "Наблюдать за файлами (мгновенная синхронизация)"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.SpinBox {
                    id: watchDebounceSpin
                    from: 500
                    to: 60000
                    stepSize: 500
                    editable: true
                    enabled: watchCheck.checked
                    Kirigami.FormData.label: "Задержка наблюдения, мс:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: watchCooldownSpin
                    from: 30
                    to: 3600
                    stepSize: 30
                    editable: true
                    enabled: watchCheck.checked
                    Kirigami.FormData.label: "Пауза между циклами наблюдения, сек:"
                    onValueChanged: root.markDirty()
                }

                QQC2.CheckBox {
                    id: emptyDirsCheck
                    text: "Синхронизировать пустые папки"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                RowLayout {
                    Layout.fillWidth: true
                    Kirigami.FormData.label: "Локальный каталог:"
                    QQC2.TextField {
                        id: localRootField
                        Layout.fillWidth: true
                        placeholderText: "например ~/YandexDisk"
                        onTextChanged: root.markDirty()
                    }
                    QQC2.Button {
                        text: "Выбрать…"
                        icon.name: "folder-open"
                        onClicked: root.pickFolder(localRootField)
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Kirigami.FormData.label: "Точка монтирования:"
                    QQC2.TextField {
                        id: requireMountField
                        Layout.fillWidth: true
                        placeholderText: "пусто = не проверять, например /Files"
                        onTextChanged: root.markDirty()
                    }
                    QQC2.Button {
                        text: "Выбрать…"
                        icon.name: "folder-open"
                        onClicked: root.pickFolder(requireMountField)
                    }
                }

                QQC2.TextField {
                    id: remoteField
                    Kirigami.FormData.label: "rclone remote:"
                    placeholderText: "yandex"
                    onTextChanged: root.markDirty()
                }

                QQC2.TextField {
                    id: remoteRootField
                    Kirigami.FormData.label: "Подкаталог в облаке:"
                    placeholderText: "пусто = корень remote"
                    onTextChanged: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "Меняйте remote и подкаталог только если понимаете, что делаете: "
                          + "это меняет источник синхронизации."
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: Kirigami.Units.smallSpacing

                FolderTree {
                    id: folderTree
                    Layout.fillWidth: true
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 24
                    folders: root.cloudFolders
                    loading: root.foldersLoading
                    onRefreshRequested: {
                        root.foldersError = "";
                        root.foldersLoading = true;
                        executable.connectSource(root.refreshFoldersCmd);
                    }
                    onSelectedFoldersChanged: root.markDirty()
                    onFolderUnchecked: function (path) {
                        root.pendingUncheck = path;
                        executable.connectSource(root.toolCommand("folder-local-state", path));
                    }
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    visible: root.foldersError !== ""
                    text: "Не удалось обновить список: " + root.foldersError
                    color: Kirigami.Theme.negativeTextColor
                    wrapMode: Text.Wrap
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.ComboBox {
                    id: conflictCombo
                    Layout.fillWidth: true
                    model: root.conflictLabels
                    Kirigami.FormData.label: "Побеждает:"
                    onActivated: root.markDirty()
                }

                QQC2.ComboBox {
                    id: loserCombo
                    Layout.fillWidth: true
                    model: root.loserLabels
                    Kirigami.FormData.label: "Проигравший:"
                    onActivated: root.markDirty()
                }

                QQC2.TextField {
                    id: suffixField
                    Kirigami.FormData.label: "Суффикс:"
                    placeholderText: "conflict"
                    onTextChanged: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "«Удалить» даёт одну актуальную версию без дубликатов: остаётся более "
                          + "свежий файл, а проигравший уходит в корзину облака."
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.SpinBox {
                    id: maxDeleteSpin
                    from: 0
                    to: 100000
                    stepSize: 100
                    Kirigami.FormData.label: "Максимум удалений за проход, файлов:"
                    onValueChanged: root.markDirty()
                }

                QQC2.TextField {
                    id: maxDeleteSizeField
                    Kirigami.FormData.label: "Максимум удаляемого объёма:"
                    placeholderText: "например 1G, пусто = без ограничения"
                    onTextChanged: root.markDirty()
                }

                QQC2.TextField {
                    id: maxLockField
                    Kirigami.FormData.label: "Возраст блокировки bisync:"
                    placeholderText: "например 2m"
                    onTextChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: skipSpin
                    from: 1
                    to: 100
                    stepSize: 1
                    Kirigami.FormData.label: "Попыток до исключения файла:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: maxRunSpin
                    from: 1
                    to: 1440
                    stepSize: 1
                    Kirigami.FormData.label: "Максимальная длительность прохода, минут:"
                    onValueChanged: root.markDirty()
                }

                QQC2.SpinBox {
                    id: stallSpin
                    from: 1
                    to: 120
                    stepSize: 1
                    Kirigami.FormData.label: "Остановка при отсутствии прогресса, минут:"
                    onValueChanged: root.markDirty()
                }

                QQC2.CheckBox {
                    id: deleteEmptyFoldersCheck
                    text: "Удалять в облаке при очистке локальной папки"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "Если удалить всю папку локально, она удалится и в облаке. "
                          + "Отключайте, если боитесь случайного удаления."
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                ColumnLayout {
                    Layout.fillWidth: true
                    Kirigami.FormData.label: "Шаблоны (по одному в строке):"
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.ScrollView {
                        id: excludesScroll
                        Layout.fillWidth: true
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 14
                        QQC2.TextArea {
                            id: excludesArea
                            width: excludesScroll.availableWidth
                            wrapMode: TextEdit.Wrap
                            onTextChanged: root.markDirty()
                        }
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        text: "Добавить готовые шаблоны:"
                        opacity: 0.7
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Button {
                            Layout.fillWidth: true
                            text: "Зависимости"
                            onClicked: root.addPatterns([
                                "**/node_modules/**", "**/.deps/**", "**/.deps-macos/**",
                                "**/.venv/**", "**/venv/**", "**/__pycache__/**", "**/*.pyc"
                            ])
                        }
                        QQC2.Button {
                            Layout.fillWidth: true
                            text: "Сборка"
                            onClicked: root.addPatterns(["**/dist/**", "**/build/**", "**/_toolchain/**"])
                        }
                        QQC2.Button {
                            Layout.fillWidth: true
                            text: "Временные"
                            onClicked: root.addPatterns([
                                "~$*", ".~lock.*", "*.tmp", ".goutputstream-*", ".DS_Store", "desktop.ini"
                            ])
                        }
                    }
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.CheckBox {
                    id: linksEnabled
                    text: "Включить публичные ссылки (контекстное меню, плазмоид)"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: linksCopy
                    text: "Копировать ссылку в буфер обмена"
                    Kirigami.FormData.label: ""
                    enabled: linksEnabled.checked
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: linksNotify
                    text: "Показывать уведомление о ссылке"
                    Kirigami.FormData.label: ""
                    enabled: linksEnabled.checked
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: linksUpload
                    text: "Загружать файл в облако перед публикацией"
                    Kirigami.FormData.label: ""
                    enabled: linksEnabled.checked
                    onToggled: root.markDirty()
                }

                QQC2.TextField {
                    id: linksRemoteField
                    Kirigami.FormData.label: "Remote для ссылок:"
                    placeholderText: "пусто = основной remote"
                    enabled: linksEnabled.checked
                    onTextChanged: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "Ссылка создаётся через rclone link. Файл вне папки синхронизации "
                          + "при необходимости сначала загружается в облако."
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.CheckBox {
                    id: notifyDone
                    text: "Сообщать о завершении синхронизации"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: notifyErrors
                    text: "Сообщать об ошибках"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: notifyConflicts
                    text: "Сообщать о конфликтах"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "Уведомления показываются через системный центр уведомлений."
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true

                QQC2.CheckBox {
                    id: autostartCheck
                    text: "Запускать службу синхронизации при входе"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: dolphinCheck
                    text: "Пункт «Яндекс.Диск — ссылка» в Dolphin"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                QQC2.CheckBox {
                    id: updateAutoCheckCheck
                    text: "Проверять обновления раз в сутки"
                    Kirigami.FormData.label: ""
                    onToggled: root.markDirty()
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        Layout.fillWidth: true
                        text: root.updateChecking ? "Проверяю…" : "Проверить обновления"
                        icon.name: "system-software-update"
                        enabled: !root.updateChecking
                        onClicked: root.checkUpdates()
                    }
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    visible: root.updateStatusText !== ""
                    text: root.updateStatusText
                    wrapMode: Text.Wrap
                    opacity: 0.85
                }

                QQC2.Button {
                    Layout.fillWidth: true
                    text: "Перезапустить службу"
                    icon.name: "view-refresh"
                    onClicked: root.runTool("restart")
                }

                QQC2.Button {
                    Layout.fillWidth: true
                    text: "Пересинхронизировать все папки"
                    icon.name: "view-refresh"
                    onClicked: resyncDialog.open()
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        Layout.fillWidth: true
                        text: "Открыть журнал"
                        icon.name: "text-x-generic"
                        onClicked: root.runTool("open-log")
                    }
                    QQC2.Button {
                        Layout.fillWidth: true
                        text: "Открыть папку"
                        icon.name: "folder-open"
                        onClicked: root.runTool("open-folder")
                    }
                    QQC2.Button {
                        Layout.fillWidth: true
                        text: "Повторить пропущенные"
                        icon.name: "view-refresh"
                        onClicked: root.runTool("retry-skipped")
                    }
                }

                QQC2.Label {
                    id: infoLabel
                    Layout.fillWidth: true
                    opacity: 0.7
                    wrapMode: Text.Wrap
                    Kirigami.FormData.isSection: true
                }
            }
        }
    }

    QQC2.Dialog {
        id: uncheckDialog
        title: "Отключить папку?"
        modal: true
        standardButtons: QQC2.Dialog.NoButton
        anchors.centerIn: parent
        width: Kirigami.Units.gridUnit * 26
        property string folderPath: ""
        property string localPath: ""

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Папка «" + uncheckDialog.folderPath + "» будет отключена от синхронизации."
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                opacity: 0.7
                text: "Локальная копия: " + uncheckDialog.localPath
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Button {
                    text: "Оставить"
                    onClicked: {
                        uncheckDialog.close();
                        root.pendingUncheck = "";
                    }
                }
                QQC2.Button {
                    text: "Удалить"
                    onClicked: {
                        root.pendingDeletes.push(uncheckDialog.folderPath);
                        uncheckDialog.close();
                        root.pendingUncheck = "";
                    }
                }
                QQC2.Button {
                    text: "Отмена"
                    onClicked: {
                        folderTree.selectPath(uncheckDialog.folderPath);
                        uncheckDialog.close();
                        root.pendingUncheck = "";
                    }
                }
            }
        }
    }

    Kirigami.PromptDialog {
        id: resyncDialog
        title: "Пересинхронизировать все папки?"
        subtitle: "rclone заново построит список файлов с обеих сторон. "
                  + "Данные не удаляются, но проход может быть долгим."
        standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
        onAccepted: root.requestResync()
    }

    // ---------- обмен с yandex-rclone-control ----------

    P5Support.DataSource {
        id: executable
        engine: "executable"
        connectedSources: []

        onNewData: function (source, data) {
            if (source === root.getConfigCmd) {
                root.applyConfig(data.stdout || "");
            } else if (source === root.updateCheckCmd) {
                root.updateChecking = false;
                try {
                    var upd = JSON.parse(data.stdout || "");
                    if (upd && upd.ok) {
                        if (upd.available && upd.latest) {
                            root.updateStatusText = "Доступна версия " + upd.latest
                                + " — установите из попапа виджета (кнопка «Скачать и установить»).";
                        } else {
                            root.updateStatusText = "Установлена последняя версия"
                                + (upd.current ? " (" + upd.current + ")" : "") + ".";
                        }
                    } else {
                        root.updateStatusText = "Не удалось проверить обновления: "
                            + ((upd && upd.error) ? upd.error : "неизвестная ошибка");
                    }
                } catch (error) {
                    root.updateStatusText = "Не удалось проверить обновления: " + String(error);
                }
            } else if (source === root.linkMenuStatusCmd) {
                try {
                    var menu = JSON.parse(data.stdout || "");
                    if (menu && menu.ok) {
                        root.applyingMenu = true;
                        root.dolphinInitial = menu.enabled === true;
                        dolphinCheck.checked = root.dolphinInitial;
                        root.applyingMenu = false;
                    }
                } catch (error) {
                    console.log("yandex-rclone: link-menu status:", error);
                }
            } else if (source === root.cloudFoldersCmd) {
                root.foldersLoading = false;
                try {
                    var cached = JSON.parse(data.stdout || "");
                    if (cached && cached.ok) {
                        root.cloudFolders = cached.folders || [];
                        root.foldersError = "";
                    } else if (cached && cached.error) {
                        root.foldersError = String(cached.error);
                    }
                } catch (error) {
                    root.foldersError = String(error);
                    console.log("yandex-rclone: cloud-folders:", error);
                }
            } else if (source === root.refreshFoldersCmd) {
                root.foldersLoading = false;
                try {
                    var listed = JSON.parse(data.stdout || "");
                    if (listed && listed.ok) {
                        root.cloudFolders = listed.folders || [];
                        root.foldersError = "";
                    } else if (listed && listed.error) {
                        root.foldersError = String(listed.error);
                        console.log("yandex-rclone: refresh-folders:", listed.error);
                    }
                } catch (error) {
                    root.foldersError = String(error);
                    console.log("yandex-rclone: refresh-folders:", error);
                }
            } else if (source.indexOf("folder-local-state") >= 0) {
                try {
                    var state = JSON.parse(data.stdout || "");
                    var folder = root.pendingUncheck;
                    if (state && state.ok && state.exists && state.hasContent && folder) {
                        uncheckDialog.folderPath = folder;
                        uncheckDialog.localPath = state.path || folder;
                        uncheckDialog.open();
                    } else {
                        root.pendingUncheck = "";
                    }
                } catch (error) {
                    root.pendingUncheck = "";
                    console.log("yandex-rclone: folder-local-state:", error);
                }
            } else if (source.indexOf("pick-folder") >= 0) {
                try {
                    var result = JSON.parse(data.stdout || "");
                    if (result && result.ok && result.path && root.pickField) {
                        root.pickField.text = result.path;
                        root.configError = "";
                    } else if (result && result.error) {
                        root.configError = String(result.error);
                    }
                } catch (error) {
                    root.configError = String(error);
                    console.log("yandex-rclone: pick-folder:", error);
                }
            } else if (source.indexOf(" set-config ") >= 0) {
                try {
                    var saved = JSON.parse(data.stdout || "");
                    if (saved && saved.ok === false) {
                        root.configError = String(saved.error
                            || "Не удалось сохранить настройки");
                    } else {
                        root.configError = "";
                    }
                } catch (error) {
                    root.configError = String(error);
                }
            }
            executable.disconnectSource(source);
        }
    }

    Component.onCompleted: root.loadConfig()
}
