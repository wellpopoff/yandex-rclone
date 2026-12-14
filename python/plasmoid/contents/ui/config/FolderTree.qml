// Дерево облачных папок с трёхсостоя́чными чекбоксами для страницы настроек.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2

import org.kde.kirigami as Kirigami

Item {
    id: root

    property var folders: []
    property var selectedFolders: []
    property bool loading: false
    property string filterText: ""

    signal refreshRequested()
    signal folderUnchecked(string path)

    property var expanded: ({})
    property var treeRoot: ({ children: ({}), order: [] })
    property int version: 0

    readonly property var visibleRows: {
        var _version = root.version;  // зависимость от выбора/раскрытия
        var query = root.filterText.trim().toLowerCase();
        var rows = [];
        if (query) {
            var all = root.allKnownPaths();
            for (var i = 0; i < all.length; ++i) {
                var p = String(all[i]);
                if (p.toLowerCase().indexOf(query) >= 0) {
                    rows.push({
                        path: p,
                        name: p,
                        depth: 0,
                        hasChildren: false,
                        expanded: false,
                        checkState: root.checkState(p)
                    });
                }
            }
            return rows;
        }

        var stack = [];
        var top = root.sortedChildren(root.treeRoot);
        for (var t = top.length - 1; t >= 0; --t) {
            stack.push({ node: top[t], depth: 0 });
        }
        while (stack.length > 0) {
            var item = stack.pop();
            var isExpanded = !!root.expanded[item.node.path];
            rows.push({
                path: item.node.path,
                name: item.node.name,
                depth: item.depth,
                hasChildren: item.node.order.length > 0,
                expanded: isExpanded,
                checkState: root.checkState(item.node.path)
            });
            if (isExpanded) {
                var kids = root.sortedChildren(item.node);
                for (var k = kids.length - 1; k >= 0; --k) {
                    stack.push({ node: kids[k], depth: item.depth + 1 });
                }
            }
        }
        return rows;
    }

    function allKnownPaths() {
        var out = [];
        for (var i = 0; i < root.folders.length; ++i) {
            out.push(String(root.folders[i]));
        }
        for (var j = 0; j < root.selectedFolders.length; ++j) {
            var path = String(root.selectedFolders[j]);
            if (out.indexOf(path) < 0) {
                out.push(path);
            }
        }
        return out;
    }

    function buildTree(paths) {
        var tree = { children: ({}), order: [] };
        for (var i = 0; i < paths.length; ++i) {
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
                    node.children[parts[j]] = {
                        name: parts[j],
                        path: acc,
                        children: ({}),
                        order: []
                    };
                    node.order.push(parts[j]);
                }
                node = node.children[parts[j]];
            }
        }
        return tree;
    }

    function rebuild() {
        root.treeRoot = root.buildTree(root.allKnownPaths());
        root.version += 1;
    }

    onFoldersChanged: rebuild()
    onSelectedFoldersChanged: root.version += 1

    function sortedChildren(node) {
        var out = [];
        for (var i = 0; i < node.order.length; ++i) {
            out.push(node.children[node.order[i]]);
        }
        out.sort(function (a, b) {
            return a.name.localeCompare(b.name);
        });
        return out;
    }

    function checkState(path) {
        if (root.selectedFolders.indexOf(path) >= 0) {
            return Qt.Checked;
        }
        var prefix = path + "/";
        for (var i = 0; i < root.selectedFolders.length; ++i) {
            if (String(root.selectedFolders[i]).indexOf(prefix) === 0) {
                return Qt.PartiallyChecked;
            }
        }
        for (var j = 0; j < root.selectedFolders.length; ++j) {
            if (path.indexOf(String(root.selectedFolders[j]) + "/") === 0) {
                return Qt.Checked;
            }
        }
        return Qt.Unchecked;
    }

    function isImplicit(path) {
        return root.checkState(path) === Qt.Checked
            && root.selectedFolders.indexOf(path) < 0;
    }

    function toggleFolder(path, checked) {
        var next = root.selectedFolders.slice();
        if (checked) {
            if (next.indexOf(path) < 0) {
                next.push(path);
            }
        } else {
            var index = next.indexOf(path);
            if (index >= 0) {
                next.splice(index, 1);
            }
        }
        var prefix = path + "/";
        next = next.filter(function (item) {
            return String(item).indexOf(prefix) !== 0;
        });
        root.selectedFolders = next;
        root.version += 1;
        if (!checked) {
            root.folderUnchecked(path);
        }
    }

    function selectPath(path) {
        var next = root.selectedFolders.slice();
        if (next.indexOf(path) < 0) {
            next.push(path);
        }
        var prefix = path + "/";
        next = next.filter(function (item) {
            return String(item).indexOf(prefix) !== 0;
        });
        root.selectedFolders = next;
        root.version += 1;
    }

    function selectAll() {
        var top = root.sortedChildren(root.treeRoot);
        var next = [];
        for (var i = 0; i < top.length; ++i) {
            next.push(top[i].path);
        }
        root.selectedFolders = next;
        root.version += 1;
    }

    function clearAll() {
        root.selectedFolders = [];
        root.version += 1;
    }

    function toggleExpanded(path) {
        var next = {};
        for (var key in root.expanded) {
            next[key] = root.expanded[key];
        }
        if (next[path]) {
            delete next[path];
        } else {
            next[path] = true;
        }
        root.expanded = next;
        root.version += 1;
    }

    function totalSelected() {
        var paths = root.allKnownPaths();
        var count = 0;
        for (var i = 0; i < paths.length; ++i) {
            if (root.checkState(paths[i]) === Qt.Checked) {
                ++count;
            }
        }
        return count;
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.TextField {
                id: searchField
                Layout.fillWidth: true
                placeholderText: "Поиск папки…"
                onTextChanged: root.filterText = text
            }
            QQC2.BusyIndicator {
                running: root.loading
                visible: root.loading
                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                Layout.preferredHeight: Kirigami.Units.iconSizes.small
            }
            QQC2.Button {
                text: "Обновить из облака"
                icon.name: "view-refresh"
                enabled: !root.loading
                onClicked: root.refreshRequested()
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                text: "Выбрать все"
                enabled: !root.loading && root.folders.length > 0
                onClicked: root.selectAll()
            }
            QQC2.Button {
                text: "Снять все"
                enabled: !root.loading && root.selectedFolders.length > 0
                onClicked: root.clearAll()
            }
            Item {
                Layout.fillWidth: true
            }
            QQC2.Label {
                text: "Отмечено: " + root.selectedFolders.length
                      + " · всего: " + root.totalSelected()
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            visible: root.folders.length === 0 && !root.loading
            wrapMode: Text.Wrap
            opacity: 0.7
            text: "Список папок ещё не загружен. Нажмите «Обновить из облака» — "
                  + "после первого обновления список кэшируется и открывается быстро."
        }

        ListView {
            id: folderList
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: root.visibleRows
            spacing: 0

            delegate: Item {
                width: folderList.width
                implicitHeight: rowLayout.implicitHeight

                RowLayout {
                    id: rowLayout
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.leftMargin: modelData.depth * Kirigami.Units.gridUnit
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.ToolButton {
                        visible: modelData.hasChildren
                        icon.name: modelData.expanded ? "arrow-down" : "arrow-right"
                        onClicked: root.toggleExpanded(modelData.path)
                    }
                    Item {
                        visible: !modelData.hasChildren
                        Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    }
                    QQC2.CheckBox {
                        id: folderCheck
                        property string folderPath: modelData.path
                        text: modelData.name
                        tristate: true
                        checkState: modelData.checkState
                        enabled: !root.isImplicit(folderPath)
                        onClicked: {
                            root.toggleFolder(folderPath, modelData.checkState !== Qt.Checked);
                            folderCheck.checkState = Qt.binding(function () {
                                return root.checkState(folderCheck.folderPath);
                            });
                        }
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }
}
