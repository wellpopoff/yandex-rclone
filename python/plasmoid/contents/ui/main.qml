import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2

import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents3
import org.kde.plasma.extras as PlasmaExtras
import org.kde.plasma.plasma5support as P5Support
import org.kde.kirigami as Kirigami

PlasmoidItem {
    id: root

    Plasmoid.title: "Яндекс.Диск"
    Plasmoid.icon: "folder-cloud"

    // ---------- состояние, полученное от yandex-rclone-control ----------

    property var status: ({})
    property var cloudFolders: []
    property string foldersError: ""
    property var pendingConflict: null
    property bool statusRunning: false
    property string actionError: ""
    property var updateState: ({})
    property bool updateChecking: false
    property bool updateStarting: false
    property string updateError: ""

    readonly property bool updateBusy: ["starting", "downloading", "verifying", "installing"]
        .indexOf(updateState.status || "") >= 0

    readonly property string toolPath: {
        var url = Qt.resolvedUrl("../tools/yandex-rclone-control").toString();
        if (url.indexOf("file://") === 0) {
            return url.substring(7);
        }
        if (url.indexOf("file:") === 0) {
            return url.substring(5);
        }
        return url;
    }

    readonly property string statusCmd: shellQuote(toolPath) + " status --brief"
    readonly property string refreshFoldersCmd: shellQuote(toolPath) + " refresh-folders"
    readonly property string cloudFoldersCmd: shellQuote(toolPath) + " cloud-folders"
    readonly property string updateStatusCmd: shellQuote(toolPath) + " update-status"
    readonly property string updateCheckCmd: shellQuote(toolPath) + " check-update --force"
    readonly property string updateStartCmd: shellQuote(toolPath) + " update --yes"

    readonly property url iconUrl: {
        var file = "yd-idle.svg";
        var state = status.state;
        if (state === "syncing") {
            file = "yd-sync.svg";
        } else if (state === "paused" || state === "stopped") {
            file = "yd-paused.svg";
        } else if (state === "error" || state === "offline") {
            file = "yd-error.svg";
        }
        return Qt.resolvedUrl("../icons/" + file);
    }

    // Цвет акцентной точки на иконке состояния (совпадает с цветом в SVG).
    readonly property color stateAccent: {
        var state = status.state;
        if (state === "error" || state === "offline") {
            return "#e01b24";
        }
        if (state === "syncing") {
            return "#fc3f1d";
        }
        if (state === "paused" || state === "stopped") {
            return "#9aa0a6";
        }
        return "#2ec27e";
    }

    readonly property var allFolders: {
        var selected = status.folders || [];
        var cloud = root.cloudFolders || [];
        var seen = ({});
        var result = [];
        for (var i = 0; i < selected.length; ++i) {
            if (!seen[selected[i]]) {
                seen[selected[i]] = true;
                result.push(selected[i]);
            }
        }
        for (var j = 0; j < cloud.length; ++j) {
            if (!seen[cloud[j]]) {
                seen[cloud[j]] = true;
                result.push(cloud[j]);
            }
        }
        result.sort();
        return result;
    }

    toolTipMainText: "Яндекс.Диск"
    toolTipSubText: {
        var text = status.stateText || "…";
        if (status.detail) {
            text += " · " + status.detail;
        }
        return text;
    }
    Plasmoid.busy: status.state === "syncing"
    Plasmoid.status: {
        var state = status.state;
        if (state === "error" || state === "offline") {
            return PlasmaCore.Types.NeedsAttentionStatus;
        }
        if (state === "syncing") {
            return PlasmaCore.Types.ActiveStatus;
        }
        return PlasmaCore.Types.PassiveStatus;
    }

    // ---------- вспомогательные функции ----------

    function shellQuote(value) {
        return "'" + String(value).replace(/'/g, "'\\''") + "'";
    }

    function runTool(command, args) {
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
        executable.connectSource(cmd);
    }

    function refreshStatus(manual) {
        if (statusRunning) {
            if (manual !== true) {
                return;
            }
            // Ручное обновление заменяет зависший запрос, а не игнорируется.
            executable.disconnectSource(statusCmd);
        }
        statusRunning = true;
        statusGuard.restart();
        executable.connectSource(statusCmd);
    }

    function refreshSoon() {
        refreshTimer.restart();
    }

    function applyStatus(text) {
        if (!text || text.trim() === "") {
            return;
        }
        try {
            var parsed = JSON.parse(text);
            if (parsed && typeof parsed === "object" && parsed.ok !== false) {
                status = parsed;
            }
        } catch (error) {
            console.log("yandex-rclone: не удалось разобрать статус:", error, text);
        }
    }

    // ---------- обновления ----------

    function refreshUpdateStatus() {
        executable.connectSource(updateStatusCmd);
    }

    function checkUpdates() {
        if (root.updateChecking) {
            return;
        }
        root.updateChecking = true;
        root.updateError = "";
        executable.connectSource(updateCheckCmd);
    }

    function startUpdate() {
        if (root.updateStarting || root.updateBusy) {
            return;
        }
        root.updateStarting = true;
        root.updateError = "";
        executable.connectSource(updateStartCmd);
    }

    function applyUpdateState(text) {
        try {
            var parsed = JSON.parse(text || "");
            if (parsed && typeof parsed === "object") {
                root.updateState = parsed;
                if (parsed.ok === false && parsed.error) {
                    root.updateError = String(parsed.error);
                } else if (parsed.ok === true) {
                    root.updateError = "";
                }
            }
        } catch (error) {
            console.log("yandex-rclone: update-state:", error, text);
        }
        if (root.updateBusy) {
            updatePollTimer.restart();
        } else {
            updatePollTimer.stop();
        }
    }

    function isFolderSelected(name) {
        return (status.folders || []).indexOf(name) >= 0;
    }

    // ---------- дерево папок ----------

    property string folderQuery: ""
    property bool foldersLoading: false
    property var expandedFolders: ({})
    property var lazyChildren: ({})
    property string lazyPendingPath: ""
    property string lazyCommand: ""
    property string pendingUncheckFolder: ""
    property string pendingUncheckPath: ""
    property string folderStateCommand: ""
    property bool showConfirmUncheck: false
    property int folderVersion: 0

    function buildFolderTree(paths) {
        var tree = { children: {} };
        for (var i = 0; i < (paths || []).length; ++i) {
            var path = String(paths[i]).replace(/^\/+|\/+$/g, "");
            if (!path) {
                continue;
            }
            var parts = path.split("/");
            var node = tree;
            var acc = "";
            for (var j = 0; j < parts.length; ++j) {
                acc = acc ? acc + "/" + parts[j] : parts[j];
                if (!node.children[parts[j]]) {
                    node.children[parts[j]] = { name: parts[j], path: acc, children: {} };
                }
                node = node.children[parts[j]];
            }
        }
        return tree;
    }

    function sortedChildren(node) {
        var result = [];
        for (var key in node.children) {
            result.push(node.children[key]);
        }
        result.sort(function (a, b) {
            return a.name.localeCompare(b.name);
        });
        return result;
    }

    function folderState(path) {
        var selected = status.folders || [];
        for (var i = 0; i < selected.length; ++i) {
            if (selected[i] === path) {
                return { state: Qt.Checked, implicit: false };
            }
            if (path.indexOf(selected[i] + "/") === 0) {
                return { state: Qt.Checked, implicit: true };
            }
        }
        for (var j = 0; j < selected.length; ++j) {
            if (selected[j].indexOf(path + "/") === 0) {
                return { state: Qt.PartiallyChecked, implicit: false };
            }
        }
        return { state: Qt.Unchecked, implicit: false };
    }

    function allKnownPaths() {
        var paths = (root.allFolders || []).slice();
        for (var key in root.lazyChildren) {
            var children = root.lazyChildren[key];
            if (Array.isArray(children)) {
                for (var i = 0; i < children.length; ++i) {
                    paths.push(children[i]);
                }
            }
        }
        return paths;
    }

    function folderRow(node, depth, expanded) {
        var info = folderState(node.path);
        var lazy = root.lazyChildren[node.path];
        return {
            path: node.path,
            name: node.name,
            depth: depth,
            hasChildren: Object.keys(node.children).length > 0
                         || lazy === undefined || lazy === null,
            expanded: expanded,
            checkState: info.state,
            implicit: info.implicit
        };
    }

    readonly property var visibleFolderRows: {
        var version = root.folderVersion;  // зависимость для раскрытия/сворачивания
        var query = (root.folderQuery || "").trim().toLowerCase();
        var known = root.allKnownPaths();
        var rows = [];
        if (query) {
            var flat = known.filter(function (path) {
                return String(path).toLowerCase().indexOf(query) >= 0;
            });
            for (var i = 0; i < flat.length; ++i) {
                rows.push({
                    path: flat[i],
                    name: flat[i],
                    depth: 0,
                    hasChildren: false,
                    expanded: false,
                    checkState: root.folderState(flat[i]).state,
                    implicit: false
                });
            }
            return rows;
        }
        var tree = root.buildFolderTree(known);
        var stack = [];
        var top = root.sortedChildren(tree);
        for (var t = top.length - 1; t >= 0; --t) {
            stack.push({ node: top[t], depth: 0 });
        }
        while (stack.length > 0) {
            var item = stack.pop();
            var isExpanded = !!root.expandedFolders[item.node.path];
            rows.push(root.folderRow(item.node, item.depth, isExpanded));
            if (isExpanded) {
                var kids = root.sortedChildren(item.node);
                for (var k = kids.length - 1; k >= 0; --k) {
                    stack.push({ node: kids[k], depth: item.depth + 1 });
                }
            }
        }
        return rows;
    }

    function toggleFolder(path) {
        if (root.lazyChildren[path] === undefined) {
            var nextLazy = {};
            for (var key in root.lazyChildren) {
                nextLazy[key] = root.lazyChildren[key];
            }
            nextLazy[path] = null;
            root.lazyChildren = nextLazy;
            root.lazyPendingPath = path;
            root.lazyCommand = shellQuote(root.toolPath) + " list-subfolders " + shellQuote(path);
            executable.connectSource(root.lazyCommand);
        }
        var next = {};
        for (var key in root.expandedFolders) {
            next[key] = root.expandedFolders[key];
        }
        if (next[path]) {
            delete next[path];
        } else {
            next[path] = true;
        }
        root.expandedFolders = next;
        root.folderVersion += 1;
    }

    function percentValue() {
        var value = Number(status.percent);
        return isFinite(value) ? value : 0;
    }

    function progressText() {
        var parts = [];
        if (status.percent !== null && status.percent !== undefined) {
            parts.push(Math.round(Number(status.percent)) + " %");
        }
        if (status.speed) {
            parts.push(formatBytes(status.speed) + "/с");
        }
        if (status.eta) {
            parts.push("осталось " + formatEta(status.eta));
        }
        return parts.join(" · ");
    }

    function formatBytes(value) {
        var number = Number(value);
        if (!isFinite(number)) {
            return "";
        }
        var units = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
        var index = 0;
        while (Math.abs(number) >= 1024 && index < units.length - 1) {
            number /= 1024;
            ++index;
        }
        return (index === 0 ? number.toFixed(0) : number.toFixed(1)) + " " + units[index];
    }

    function formatEta(seconds) {
        var value = Number(seconds);
        if (!isFinite(value) || value < 0) {
            return "";
        }
        if (value < 60) {
            return Math.round(value) + " с";
        }
        if (value < 3600) {
            return Math.floor(value / 60) + " мин " + Math.round(value % 60) + " с";
        }
        return Math.floor(value / 3600) + " ч " + Math.floor((value % 3600) / 60) + " мин";
    }

    function formatTime(iso) {
        if (!iso) {
            return "";
        }
        var date = new Date(iso);
        if (isNaN(date.getTime())) {
            return iso;
        }
        return Qt.formatDateTime(date, "dd.MM HH:mm");
    }

    function recentConflicts() {
        return (status.conflicts || []).slice(-5);
    }

    function statusColor() {
        var state = root.status.state;
        if (state === "error" || state === "offline") {
            return Kirigami.Theme.negativeTextColor;
        }
        if (state === "syncing") {
            return Kirigami.Theme.highlightColor;
        }
        if (state === "paused" || state === "stopped") {
            return Kirigami.Theme.neutralTextColor;
        }
        return Kirigami.Theme.positiveTextColor;
    }

    // ---------- действия ----------

    function syncNow() {
        runTool("sync");
        refreshSoon();
    }

    function togglePause() {
        runTool(status.paused ? "resume" : "pause");
        refreshSoon();
    }

    function startService() {
        runTool("start");
        refreshSoon();
    }

    function handoff() {
        runTool("handoff");
        refreshSoon();
    }

    function setFolder(name, enabled) {
        if (!enabled) {
            // Пока ждём folder-local-state или открыт диалог, второй запрос
            // перезаписал бы pendingUncheckFolder и первый ответ потерялся бы.
            if (root.folderStateCommand !== "" || root.showConfirmUncheck) {
                return;
            }
            root.pendingUncheckFolder = name;
            root.folderStateCommand = shellQuote(root.toolPath)
                + " folder-local-state " + shellQuote(name);
            executable.connectSource(root.folderStateCommand);
            // Пока ждём ответа, папка ещё синхронизируется — возвращаем галочку.
            root.folderVersion += 1;
            return;
        }
        runTool("set-folder", [name, "on"]);
        root.folderVersion += 1;
        refreshSoon();
    }

    function confirmUncheck(deleteLocal) {
        var name = root.pendingUncheckFolder;
        root.showConfirmUncheck = false;
        root.pendingUncheckFolder = "";
        root.pendingUncheckPath = "";
        if (!name) {
            root.folderVersion += 1;
            return;
        }
        runTool("set-folder", [name, deleteLocal ? "off-delete" : "off"]);
        root.folderVersion += 1;
        refreshSoon();
    }

    function cancelUncheck() {
        root.showConfirmUncheck = false;
        root.pendingUncheckFolder = "";
        root.pendingUncheckPath = "";
        root.folderVersion += 1;
    }

    function refreshFolders() {
        if (root.foldersLoading) {
            return;
        }
        root.foldersError = "";
        root.foldersLoading = true;
        executable.connectSource(refreshFoldersCmd);
    }

    function retrySkipped() {
        runTool("retry-skipped");
        refreshSoon();
    }

    function openFolder() {
        runTool("open-folder");
    }

    function openLog() {
        runTool("open-log");
    }

    function openWeb() {
        runTool("open-web");
    }

    component SectionCard: Rectangle {
        id: card

        default property alias contentData: cardColumn.data
        property string title: ""

        Layout.fillWidth: true
        implicitHeight: cardColumn.implicitHeight + Kirigami.Units.largeSpacing * 2
        color: Kirigami.Theme.alternateBackgroundColor
        radius: Kirigami.Units.cornerRadius
        border.width: 1
        border.color: Qt.rgba(Kirigami.Theme.textColor.r,
                              Kirigami.Theme.textColor.g,
                              Kirigami.Theme.textColor.b, 0.12)

        ColumnLayout {
            id: cardColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Heading {
                Layout.fillWidth: true
                visible: card.title !== ""
                text: card.title
                level: 4
            }
        }
    }

    // ---------- компактное представление в панели ----------

    compactRepresentation: MouseArea {
        id: compact
        Layout.minimumWidth: Kirigami.Units.iconSizes.smallMedium
        Layout.minimumHeight: Kirigami.Units.iconSizes.smallMedium
        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
        Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
        hoverEnabled: true
        onClicked: root.expanded = !root.expanded

        // Kirigami.Icon с file://-URL в Plasma 6.8 показывает белую заглушку,
        // поэтому рисуем SVG напрямую (StatusIcon: Image + перекраска контура).
        StatusIcon {
            anchors.fill: parent
            source: root.iconUrl
            accent: root.stateAccent
            opacity: compact.containsMouse ? 0.8 : 1.0
        }

        Rectangle {
            visible: root.updateState.available === true || root.status.updateAvailable === true
            width: Math.max(6, Kirigami.Units.smallSpacing)
            height: width
            radius: width / 2
            color: Kirigami.Theme.highlightColor
            border.color: Kirigami.Theme.backgroundColor
            border.width: 1
            anchors.right: parent.right
            anchors.top: parent.top
        }
    }

    // ---------- полное представление (попап) ----------

    fullRepresentation: PlasmaExtras.Representation {
        Layout.minimumWidth: Kirigami.Units.gridUnit * 20
        Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        Layout.maximumWidth: Kirigami.Units.gridUnit * 34
        Layout.minimumHeight: Kirigami.Units.gridUnit * 14
        Layout.preferredHeight: Kirigami.Units.gridUnit * 28
        Layout.maximumHeight: Kirigami.Units.gridUnit * 40
        collapseMarginsHint: true
        QQC2.StackView {
            id: pageStack
            anchors.fill: parent
            initialItem: mainPage

            Component {
                id: mainPage

                Item {
                    implicitWidth: Kirigami.Units.gridUnit * 24
                    implicitHeight: Kirigami.Units.gridUnit * 30

                    Flickable {
                        anchors.fill: parent
                        contentWidth: width
                        contentHeight: mainColumn.implicitHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds

                        ColumnLayout {
                            id: mainColumn
                            width: parent.width
                            spacing: Kirigami.Units.smallSpacing

                            PlasmaComponents3.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                visible: root.actionError !== ""
                                text: root.actionError
                                color: Kirigami.Theme.negativeTextColor
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                StatusIcon {
                                    Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                                    Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                                    source: root.iconUrl
                                    accent: root.stateAccent
                                }

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 0

                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        text: "Яндекс.Диск"
                                        font.bold: true
                                    }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: Kirigami.Units.smallSpacing

                                        Rectangle {
                                            Layout.preferredWidth: Kirigami.Units.smallSpacing * 1.5
                                            Layout.preferredHeight: Kirigami.Units.smallSpacing * 1.5
                                            radius: width / 2
                                            color: root.statusColor()
                                        }
                                        PlasmaComponents3.Label {
                                            Layout.fillWidth: true
                                            text: root.status.stateText || "…"
                                            opacity: 0.8
                                            elide: Text.ElideRight
                                        }
                                    }
                                }

                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: root.status.state === "syncing"
                                        && (root.status.foldersTotal || 0) > 0
                                    text: "Папки: " + (root.status.foldersDone || 0)
                                        + " из " + (root.status.foldersTotal || 0)
                                    opacity: 0.7
                                }

                                PlasmaComponents3.ToolButton {
                                    icon.name: "view-refresh"
                                    onClicked: root.refreshStatus(true)
                                }
                            }

                            SectionCard {
                                title: "Состояние"

                                PlasmaComponents3.ProgressBar {
                                    Layout.fillWidth: true
                                    visible: root.status.state === "syncing"
                                    from: 0
                                    to: 100
                                    value: root.percentValue()
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: root.status.state === "syncing"
                                    text: root.progressText()
                                    opacity: 0.7
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: (root.status.detail || "") !== "" && root.status.state !== "syncing"
                                    text: root.status.detail || ""
                                    opacity: 0.7
                                    wrapMode: Text.Wrap
                                    maximumLineCount: 3
                                    elide: Text.ElideRight
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: root.status.state !== "syncing"
                                    text: root.status.lastOk
                                          ? "Последняя: " + root.formatTime(root.status.lastOk)
                                          : "Ещё не синхронизировалось"
                                    opacity: 0.7
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: (root.status.quota || {}).free > 0
                                    text: (root.status.quota || {}).free > 0
                                          ? "Свободно в облаке: " + root.formatBytes(root.status.quota.free)
                                          : ""
                                    opacity: 0.7
                                }
                            }

                            SectionCard {
                                title: "Действия"

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 3
                                        text: "Синхронизировать сейчас"
                                        icon.name: "view-refresh"
                                        enabled: root.status.active === true
                                        onClicked: root.syncNow()
                                    }
                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 3
                                        text: "Завершить и передать"
                                        icon.name: "document-send"
                                        onClicked: root.handoff()
                                    }
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        visible: root.status.active === true
                                        text: root.status.paused ? "Продолжить" : "Пауза"
                                        icon.name: root.status.paused ? "media-playback-start" : "media-playback-pause"
                                        onClicked: root.togglePause()
                                    }
                                    PlasmaComponents3.ToolButton {
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                                        icon.name: "configure"
                                        onClicked: {
                                            root.expanded = false;
                                            Plasmoid.internalAction("configure").trigger();
                                        }
                                    }
                                }

                                PlasmaComponents3.Button {
                                    Layout.fillWidth: true
                                    Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                    visible: root.status.active !== true
                                    text: "Запустить службу"
                                    icon.name: "media-playback-start"
                                    onClicked: root.startService()
                                }
                            }

                            SectionCard {
                                title: "Папки синхронизации"

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        text: "Выбрать папки: " + ((root.status.folders || []).length)
                                        icon.name: "folder-cloud"
                                        onClicked: {
                                            if (root.cloudFolders.length === 0) {
                                                root.foldersLoading = true;
                                                executable.connectSource(root.cloudFoldersCmd);
                                            }
                                            pageStack.push(foldersPage);
                                        }
                                    }
                                    PlasmaComponents3.ToolButton {
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                                        icon.name: "view-refresh"
                                        text: "Быстро загрузить список папок"
                                        enabled: !root.foldersLoading
                                        onClicked: {
                                            root.foldersLoading = true;
                                            executable.connectSource(root.cloudFoldersCmd);
                                        }
                                    }
                                    PlasmaComponents3.BusyIndicator {
                                        running: root.foldersLoading
                                        visible: root.foldersLoading
                                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                                        Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                                    }
                                }

                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: root.foldersError !== ""
                                    text: "Не удалось обновить список: " + root.foldersError
                                    color: Kirigami.Theme.negativeTextColor
                                    wrapMode: Text.Wrap
                                }
                            }

                            SectionCard {
                                title: "Информация"

                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: (root.status.conflictCount || 0) > 0
                                    text: "Конфликты: " + (root.status.conflictCount || 0)
                                    font.bold: true
                                    color: Kirigami.Theme.negativeTextColor
                                }

                                Repeater {
                                    model: root.recentConflicts()
                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        text: (modelData.folder ? modelData.folder + ": " : "") + (modelData.message || "")
                                        opacity: 0.7
                                        wrapMode: Text.Wrap
                                        maximumLineCount: 2
                                        elide: Text.ElideRight
                                    }
                                }

                                PlasmaComponents3.Button {
                                    Layout.fillWidth: true
                                    visible: (root.status.conflictCount || 0) > 0
                                    text: "Открыть страницу конфликтов"
                                    onClicked: pageStack.push(conflictsPage)
                                }

                                PlasmaComponents3.Button {
                                    Layout.fillWidth: true
                                    visible: (root.status.conflictCount || 0) > 0
                                    text: "Скрыть из списка"
                                    onClicked: clearConflictsDialog.open()
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    visible: (root.status.skipped || []).length > 0

                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        text: "Пропущенные файлы: " + (root.status.skipped || []).length
                                        color: Kirigami.Theme.neutralTextColor
                                    }
                                    PlasmaComponents3.Button {
                                        text: "Повторить"
                                        onClicked: root.retrySkipped()
                                    }
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        wrapMode: Text.Wrap
                                        text: {
                                            if (root.updateState.status === "starting") {
                                                return "Запуск обновления…";
                                            }
                                            if (root.updateState.status === "downloading") {
                                                return "Скачивание обновления…";
                                            }
                                            if (root.updateState.status === "verifying") {
                                                return "Проверка обновления…";
                                            }
                                            if (root.updateState.status === "installing") {
                                                return "Установка обновления…";
                                            }
                                            if (root.updateChecking) {
                                                return "Проверка обновлений…";
                                            }
                                            if (root.updateState.available === true) {
                                                return "Доступно обновление " + (root.updateState.latest || "");
                                            }
                                            if (root.updateState.current) {
                                                return "Версия " + root.updateState.current + " — последняя";
                                            }
                                            return "Проверить наличие обновлений";
                                        }
                                        color: root.updateState.available === true
                                            ? Kirigami.Theme.highlightColor
                                            : Kirigami.Theme.textColor
                                    }

                                    PlasmaComponents3.Button {
                                        text: root.updateChecking ? "Проверяю…" : "Проверить"
                                        icon.name: "view-refresh"
                                        enabled: !root.updateBusy && !root.updateChecking
                                            && !root.updateStarting
                                        onClicked: root.checkUpdates()
                                    }
                                }

                                PlasmaComponents3.Button {
                                    Layout.fillWidth: true
                                    visible: root.updateState.available === true && !root.updateBusy
                                    text: "Скачать и установить " + (root.updateState.latest || "")
                                    icon.name: "system-software-update"
                                    enabled: !root.updateStarting
                                    onClicked: updateDialog.open()
                                }

                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    visible: root.updateError !== ""
                                        || root.updateState.status === "done"
                                        || root.updateState.status === "error"
                                    text: root.updateError !== ""
                                        ? root.updateError
                                        : (root.updateState.message || "")
                                    color: (root.updateError !== "" || root.updateState.status === "error")
                                        ? Kirigami.Theme.negativeTextColor
                                        : Kirigami.Theme.textColor
                                    opacity: 0.85
                                    wrapMode: Text.Wrap
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        text: "Папка"
                                        icon.name: "folder-open"
                                        onClicked: root.openFolder()
                                    }
                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        text: "Журнал"
                                        icon.name: "text-x-generic"
                                        onClicked: root.openLog()
                                    }
                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                                        text: "Облако"
                                        icon.name: "folder-cloud"
                                        onClicked: root.openWeb()
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Component {
                id: foldersPage

                Item {
                    implicitWidth: Kirigami.Units.gridUnit * 24
                    implicitHeight: foldersColumn.implicitHeight + Kirigami.Units.gridUnit

                    ColumnLayout {
                        id: foldersColumn
                        anchors.fill: parent
                        anchors.margins: Kirigami.Units.smallSpacing
                        spacing: Kirigami.Units.smallSpacing

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Kirigami.Units.smallSpacing

                            PlasmaComponents3.ToolButton {
                                icon.name: "go-previous"
                                onClicked: {
                                    if (root.showConfirmUncheck) {
                                        root.cancelUncheck();
                                    }
                                    pageStack.pop();
                                }
                            }
                            PlasmaComponents3.Label {
                                Layout.fillWidth: true
                                text: "Папки синхронизации"
                                font.bold: true
                            }
                            PlasmaComponents3.Label {
                                visible: root.foldersLoading
                                text: "загрузка…"
                                opacity: 0.6
                            }
                            PlasmaComponents3.ToolButton {
                                icon.name: "view-refresh"
                                enabled: !root.foldersLoading
                                onClicked: root.refreshFolders()
                            }
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            visible: root.showConfirmUncheck
                            color: Kirigami.Theme.alternateBackgroundColor
                            radius: Kirigami.Units.cornerRadius
                            border.width: 1
                            border.color: Qt.rgba(Kirigami.Theme.textColor.r,
                                                  Kirigami.Theme.textColor.g,
                                                  Kirigami.Theme.textColor.b, 0.12)
                            implicitHeight: confirmLayout.implicitHeight + Kirigami.Units.largeSpacing * 2

                            ColumnLayout {
                                id: confirmLayout
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.margins: Kirigami.Units.largeSpacing
                                spacing: Kirigami.Units.smallSpacing

                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    wrapMode: Text.Wrap
                                    font.bold: true
                                    text: "Отключить папку «" + root.pendingUncheckFolder + "»?"
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    wrapMode: Text.Wrap
                                    opacity: 0.7
                                    text: "Локальная копия: " + root.pendingUncheckPath + ". "
                                          + "Удалить её или оставить? Облачная копия не затрагивается."
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        text: "Оставить"
                                        onClicked: root.confirmUncheck(false)
                                    }
                                    PlasmaComponents3.Button {
                                        Layout.fillWidth: true
                                        text: "Удалить"
                                        onClicked: root.confirmUncheck(true)
                                    }
                                    PlasmaComponents3.Button {
                                        text: "Отмена"
                                        onClicked: root.cancelUncheck()
                                    }
                                }
                            }
                        }

                        PlasmaComponents3.TextField {
                            Layout.fillWidth: true
                            placeholderText: "Поиск папки…"
                            text: root.folderQuery
                            onTextChanged: root.folderQuery = text
                        }

                        ListView {
                            id: foldersList
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.minimumHeight: Kirigami.Units.gridUnit * 8
                            clip: true
                            model: root.visibleFolderRows
                            spacing: 0

                            delegate: Item {
                                width: foldersList.width
                                implicitHeight: folderRowLayout.implicitHeight

                                RowLayout {
                                    id: folderRowLayout
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.leftMargin: modelData.depth * Kirigami.Units.gridUnit
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.ToolButton {
                                        visible: modelData.hasChildren
                                        icon.name: modelData.expanded ? "arrow-down" : "arrow-right"
                                        onClicked: root.toggleFolder(modelData.path)
                                    }
                                    Item {
                                        visible: !modelData.hasChildren
                                        Layout.preferredWidth: Kirigami.Units.iconSizes.small
                                    }
                                    PlasmaComponents3.CheckBox {
                                        id: folderCheck
                                        Layout.fillWidth: true
                                        property string folderPath: modelData.path
                                        text: modelData.name
                                        tristate: true
                                        checkState: modelData.checkState
                                        enabled: !modelData.implicit
                                            && root.folderStateCommand === ""
                                            && !root.showConfirmUncheck
                                        onClicked: {
                                            root.setFolder(folderPath, modelData.checkState !== Qt.Checked);
                                            // Клик обрывает привязку checkState — восстанавливаем её,
                                            // чтобы галочка снова следовала за конфигом.
                                            folderCheck.checkState = Qt.binding(function() {
                                                return root.folderState(folderCheck.folderPath).state;
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        PlasmaComponents3.Label {
                            Layout.fillWidth: true
                            visible: root.visibleFolderRows.length === 0
                            text: root.folderQuery ? "Ничего не найдено" : "Папок нет"
                            opacity: 0.6
                        }

                        PlasmaComponents3.Button {
                            Layout.fillWidth: true
                            text: root.foldersLoading ? "Обновляю…" : "Обновить из облака"
                            icon.name: "view-refresh"
                            enabled: !root.foldersLoading
                            onClicked: root.refreshFolders()
                        }
                    }
                }
            }

            Component {
                id: conflictsPage

                Item {
                    implicitWidth: Kirigami.Units.gridUnit * 24
                    implicitHeight: Kirigami.Units.gridUnit * 30

                    Flickable {
                        anchors.fill: parent
                        contentWidth: width
                        contentHeight: conflictsColumn.implicitHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds

                        ColumnLayout {
                            id: conflictsColumn
                            width: parent.width
                            spacing: Kirigami.Units.smallSpacing

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                PlasmaComponents3.ToolButton {
                                    icon.name: "go-previous"
                                    onClicked: pageStack.pop()
                                }
                                PlasmaComponents3.Label {
                                    Layout.fillWidth: true
                                    text: "Конфликты"
                                    font.bold: true
                                }
                                PlasmaComponents3.ToolButton {
                                    icon.name: "edit-clear-all"
                                    visible: (root.status.conflicts || []).length > 0
                                    onClicked: clearConflictsDialog.open()
                                }
                            }

                            PlasmaComponents3.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                visible: root.actionError !== ""
                                text: root.actionError
                                color: Kirigami.Theme.negativeTextColor
                            }

                            Rectangle {
                                Layout.fillWidth: true
                                visible: root.pendingConflict !== null
                                color: Kirigami.Theme.alternateBackgroundColor
                                radius: Kirigami.Units.cornerRadius
                                border.width: 1
                                border.color: Qt.rgba(Kirigami.Theme.textColor.r,
                                                      Kirigami.Theme.textColor.g,
                                                      Kirigami.Theme.textColor.b, 0.12)
                                implicitHeight: conflictConfirm.implicitHeight
                                    + Kirigami.Units.largeSpacing * 2

                                ColumnLayout {
                                    id: conflictConfirm
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.margins: Kirigami.Units.largeSpacing
                                    spacing: Kirigami.Units.smallSpacing

                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        wrapMode: Text.Wrap
                                        font.bold: true
                                        text: "Удалить конфликтные копии для «"
                                              + (root.pendingConflict ? root.pendingConflict.path : "")
                                              + "»?"
                                    }
                                    PlasmaComponents3.Label {
                                        Layout.fillWidth: true
                                        wrapMode: Text.Wrap
                                        opacity: 0.7
                                        text: "Будут удалены локальные копии конфликта рядом с этим файлом. "
                                              + "Копия в облаке удалится при следующей синхронизации."
                                    }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: Kirigami.Units.smallSpacing

                                        PlasmaComponents3.Button {
                                            Layout.fillWidth: true
                                            text: "Удалить"
                                            onClicked: {
                                                var target = root.pendingConflict;
                                                root.pendingConflict = null;
                                                if (target) {
                                                    root.runTool("delete-conflict",
                                                                 [target.folder, target.path]);
                                                    root.refreshSoon();
                                                }
                                            }
                                        }
                                        PlasmaComponents3.Button {
                                            Layout.fillWidth: true
                                            text: "Отмена"
                                            onClicked: root.pendingConflict = null
                                        }
                                    }
                                }
                            }

                            PlasmaComponents3.Label {
                                Layout.fillWidth: true
                                visible: (root.status.conflicts || []).length === 0
                                text: "Конфликтов нет"
                                opacity: 0.6
                            }

                            Repeater {
                                model: root.status.conflicts || []

                                delegate: Rectangle {
                                    Layout.fillWidth: true
                                    color: Kirigami.Theme.alternateBackgroundColor
                                    radius: Kirigami.Units.cornerRadius
                                    border.width: 1
                                    border.color: Qt.rgba(Kirigami.Theme.textColor.r,
                                                          Kirigami.Theme.textColor.g,
                                                          Kirigami.Theme.textColor.b, 0.12)
                                    implicitHeight: conflictCard.implicitHeight
                                        + Kirigami.Units.largeSpacing * 2

                                    ColumnLayout {
                                        id: conflictCard
                                        anchors.left: parent.left
                                        anchors.right: parent.right
                                        anchors.top: parent.top
                                        anchors.margins: Kirigami.Units.largeSpacing
                                        spacing: Kirigami.Units.smallSpacing

                                        PlasmaComponents3.Label {
                                            Layout.fillWidth: true
                                            wrapMode: Text.Wrap
                                            font.bold: true
                                            text: (modelData.folder ? modelData.folder + ": " : "")
                                                  + (modelData.path || "—")
                                        }
                                        PlasmaComponents3.Label {
                                            Layout.fillWidth: true
                                            wrapMode: Text.Wrap
                                            opacity: 0.8
                                            text: modelData.message || ""
                                        }
                                        PlasmaComponents3.Label {
                                            Layout.fillWidth: true
                                            visible: !!modelData.time
                                            opacity: 0.6
                                            text: root.formatTime(modelData.time)
                                        }
                                        RowLayout {
                                            Layout.fillWidth: true
                                            spacing: Kirigami.Units.smallSpacing

                                            PlasmaComponents3.Button {
                                                Layout.fillWidth: true
                                                text: "Открыть папку"
                                                enabled: !!modelData.path
                                                onClicked: root.runTool("open-conflict",
                                                                        [modelData.folder, modelData.path])
                                            }
                                            PlasmaComponents3.Button {
                                                Layout.fillWidth: true
                                                text: "Удалить копию"
                                                enabled: !!modelData.path
                                                onClicked: root.pendingConflict = {
                                                    folder: modelData.folder,
                                                    path: modelData.path
                                                }
                                            }
                                            PlasmaComponents3.Button {
                                                Layout.fillWidth: true
                                                text: "Скрыть"
                                                enabled: !!modelData.path
                                                onClicked: {
                                                    root.runTool("dismiss-conflict",
                                                                 [modelData.folder, modelData.path]);
                                                    root.refreshSoon();
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            PlasmaComponents3.Button {
                                Layout.fillWidth: true
                                text: "Журнал"
                                icon.name: "text-x-generic"
                                onClicked: root.runTool("open-log")
                            }
                        }
                    }
                }
            }
        }
    }

    Kirigami.PromptDialog {
        id: updateDialog
        title: "Установить обновление " + (root.updateState.latest || "") + "?"
        subtitle: "Настройки и состояние синхронизации сохранятся. Текущий проход синхронизации кратко прервётся. После установки перезапустите панель или виджет, чтобы применить новый интерфейс."
        standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
        onAccepted: root.startUpdate()
    }

    // ---------- источники данных ----------

    P5Support.DataSource {
        id: executable
        engine: "executable"
        connectedSources: []

        onNewData: function (source, data) {
            if (source === root.statusCmd) {
                root.statusRunning = false;
                statusGuard.stop();
                root.applyStatus(data.stdout || "");
            } else if (source === root.updateStatusCmd) {
                root.applyUpdateState(data.stdout || "");
            } else if (source === root.updateCheckCmd) {
                root.updateChecking = false;
                root.applyUpdateState(data.stdout || "");
            } else if (source === root.updateStartCmd) {
                root.updateStarting = false;
                try {
                    var started = JSON.parse(data.stdout || "");
                    if (started && started.ok) {
                        root.updateError = "";
                        root.refreshUpdateStatus();
                        updatePollTimer.restart();
                    } else {
                        root.updateError = String((started && started.error)
                            || "Не удалось запустить обновление");
                    }
                } catch (error) {
                    root.updateError = String(error);
                }
            } else if (source === root.cloudFoldersCmd) {
                root.foldersLoading = false;
                try {
                    var cached = JSON.parse(data.stdout || "");
                    if (cached && cached.ok) {
                        root.cloudFolders = cached.folders || [];
                        root.foldersError = "";
                        if (root.cloudFolders.length === 0) {
                            console.log("yandex-rclone: кэш папок пуст, нужно обновление из облака");
                        }
                    } else if (cached && cached.error) {
                        root.foldersError = String(cached.error);
                    }
                } catch (error) {
                    root.foldersError = String(error);
                    console.log("yandex-rclone: cloud-folders:", error);
                }
                root.refreshSoon();
            } else if (source === root.refreshFoldersCmd) {
                root.foldersLoading = false;
                try {
                    var result = JSON.parse(data.stdout || "");
                    if (result && result.ok && result.folders) {
                        root.cloudFolders = result.folders;
                        root.foldersError = "";
                    } else if (result && result.error) {
                        root.foldersError = String(result.error);
                        console.log("yandex-rclone: refresh-folders:", result.error);
                    }
                } catch (error) {
                    root.foldersError = String(error);
                    console.log("yandex-rclone: refresh-folders:", error);
                }
                root.refreshSoon();
            } else if (root.folderStateCommand !== "" && source === root.folderStateCommand) {
                var folderName = root.pendingUncheckFolder;
                root.folderStateCommand = "";
                var folderState = {};
                try {
                    folderState = JSON.parse(data.stdout || "");
                } catch (error) {
                    folderState = {};
                }
                if (folderState && folderState.ok && folderState.exists && folderState.hasContent) {
                    root.pendingUncheckFolder = folderName;
                    root.pendingUncheckPath = folderState.path || folderName;
                    root.showConfirmUncheck = true;
                } else {
                    root.pendingUncheckFolder = "";
                    runTool("set-folder", [folderName, "off"]);
                    root.folderVersion += 1;
                    refreshSoon();
                }
            } else if (root.lazyCommand !== "" && source === root.lazyCommand) {
                var lazyPath = root.lazyPendingPath;
                try {
                    var lazyResult = JSON.parse(data.stdout || "");
                    var nextLazy = {};
                    for (var key in root.lazyChildren) {
                        nextLazy[key] = root.lazyChildren[key];
                    }
                    nextLazy[lazyPath] = (lazyResult && lazyResult.ok && lazyResult.folders)
                        ? lazyResult.folders : [];
                    root.lazyChildren = nextLazy;
                } catch (error) {
                    console.log("yandex-rclone: list-subfolders:", error);
                }
                root.lazyPendingPath = "";
                root.lazyCommand = "";
                root.folderVersion += 1;
            } else {
                try {
                    var result = JSON.parse(data.stdout || "");
                    if (result && typeof result === "object" && result.ok === false) {
                        root.actionError = String(result.error || "Команда не выполнена");
                        actionErrorTimer.restart();
                    }
                } catch (error) {
                    // Не JSON — молча обновляем статус.
                }
                root.refreshSoon();
            }
            executable.disconnectSource(source);
        }
    }

    Timer {
        id: actionErrorTimer
        interval: 8000
        onTriggered: root.actionError = ""
    }

    Timer {
        id: updatePollTimer
        interval: 2000
        running: false
        repeat: true
        onTriggered: {
            if (root.updateBusy || root.updateStarting) {
                root.refreshUpdateStatus();
            } else {
                stop();
            }
        }
    }

    Timer {
        id: refreshTimer
        interval: 2000
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refreshStatus()
    }

    Timer {
        id: statusGuard
        interval: 15000
        onTriggered: root.statusRunning = false
    }

    QQC2.Dialog {
        id: clearConflictsDialog
        title: "Скрыть конфликты?"
        modal: true
        anchors.centerIn: parent
        width: Kirigami.Units.gridUnit * 26
        standardButtons: QQC2.Dialog.NoButton

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            PlasmaComponents3.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Записи о конфликтах исчезнут из виджета."
            }
            PlasmaComponents3.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                opacity: 0.7
                text: "Файлы конфликтов останутся на диске. Удалить их можно "
                      + "кнопкой «Удалить копию» в карточке конфликта."
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                PlasmaComponents3.Button {
                    Layout.fillWidth: true
                    text: "Скрыть"
                    onClicked: {
                        clearConflictsDialog.close();
                        root.runTool("clear-conflicts");
                        root.refreshSoon();
                    }
                }
                PlasmaComponents3.Button {
                    Layout.fillWidth: true
                    text: "Отмена"
                    onClicked: clearConflictsDialog.close()
                }
            }
        }
    }

    Component.onCompleted: {
        root.refreshStatus();
        root.refreshUpdateStatus();
    }
}
