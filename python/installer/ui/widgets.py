"""Виджеты мастера: таблица проверок, дерево папок, журнал."""

from __future__ import annotations

from PyQt6.QtCore import Qt
from PyQt6.QtGui import QBrush, QColor, QFont
from PyQt6.QtWidgets import (
    QAbstractItemView,
    QHeaderView,
    QLineEdit,
    QPlainTextEdit,
    QTableWidget,
    QTableWidgetItem,
    QTreeWidget,
    QTreeWidgetItem,
)


class DepsTable(QTableWidget):
    def __init__(self, parent=None):
        super().__init__(0, 3, parent)
        self.setHorizontalHeaderLabels(["Компонент", "Состояние", "Подсказка"])
        self.verticalHeader().setVisible(False)
        self.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
        self.setShowGrid(False)
        self.setAlternatingRowColors(True)
        header = self.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.Stretch)

    def set_deps(self, items: list[dict]) -> None:
        self.setRowCount(0)
        for dep in items:
            row = self.rowCount()
            self.insertRow(row)
            ok = bool(dep.get("ok"))
            title = str(dep.get("title") or dep.get("id") or "")
            if dep.get("required"):
                title += " *"
            detail = str(dep.get("detail") or "")
            hint_text = "" if ok else str(dep.get("hint") or "")
            for col, text in enumerate((title, ("✓ " if ok else "✗ ") + detail, hint_text)):
                cell = QTableWidgetItem(text)
                if not ok:
                    cell.setForeground(QBrush(QColor("#c0392b" if dep.get("required") else "#b9770e")))
                if dep.get("required") and not ok:
                    font = QFont(cell.font())
                    font.setBold(True)
                    cell.setFont(font)
                self.setItem(row, col, cell)

    def missing(self) -> list[dict]:
        return getattr(self, "_deps", [])


class FolderTree(QTreeWidget):
    """Дерево папок облака с чекбоксами и поиском."""

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setColumnCount(1)
        self.setHeaderHidden(True)
        self.setUniformRowHeights(True)
        self.setAlternatingRowColors(False)
        self.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self._updating = False
        self.itemChanged.connect(self._on_item_changed)

    def set_folders(self, folders: list[str], selected: list[str] | None = None) -> None:
        self.clear()
        chosen = set(selected or [])
        nodes: dict[str, QTreeWidgetItem] = {}
        make_all = not chosen
        for path in sorted(folders):
            parts = [p for p in path.split("/") if p]
            parent = None
            acc = []
            for part in parts:
                acc.append(part)
                key = "/".join(acc)
                node = nodes.get(key)
                if node is None:
                    node = QTreeWidgetItem([part])
                    node.setFlags(node.flags() | Qt.ItemFlag.ItemIsUserCheckable)
                    node.setData(0, Qt.ItemDataRole.UserRole, key)
                    if parent is None:
                        self.addTopLevelItem(node)
                    else:
                        parent.addChild(node)
                    nodes[key] = node
                parent = node
        self._updating = True
        for key, node in nodes.items():
            state = (make_all or key in chosen
                     or any(key.startswith(other + "/") for other in chosen))
            node.setCheckState(0, Qt.CheckState.Checked if state else Qt.CheckState.Unchecked)
        for key in sorted(nodes, key=lambda k: k.count("/"), reverse=True):
            self._sync_parent(nodes[key].parent())
        self._updating = False
        self.expandToDepth(0)

    def _on_item_changed(self, item: QTreeWidgetItem, _column: int) -> None:
        if self._updating:
            return
        self._updating = True
        state = item.checkState(0)
        if state in (Qt.CheckState.Checked, Qt.CheckState.Unchecked):
            for child in self._descendants(item):
                child.setCheckState(0, state)
        self._sync_parent(item.parent())
        self._updating = False

    @staticmethod
    def _descendants(item: QTreeWidgetItem):
        for i in range(item.childCount()):
            child = item.child(i)
            yield child
            yield from FolderTree._descendants(child)

    def _sync_parent(self, item: QTreeWidgetItem | None) -> None:
        while item is not None:
            total = item.childCount()
            checked = sum(1 for i in range(total)
                          if item.child(i).checkState(0) == Qt.CheckState.Checked)
            if checked == 0:
                state = Qt.CheckState.Unchecked
            elif checked == total:
                state = Qt.CheckState.Checked
            else:
                state = Qt.CheckState.PartiallyChecked
            item.setCheckState(0, state)
            item = item.parent()

    def checked_folders(self) -> list[str]:
        out: list[str] = []
        it = self._iterate(self.invisibleRootItem())
        for item in it:
            if item.checkState(0) == Qt.CheckState.Checked:
                path = item.data(0, Qt.ItemDataRole.UserRole)
                if path:
                    out.append(str(path))
        return out

    @staticmethod
    def _iterate(root: QTreeWidgetItem):
        for i in range(root.childCount()):
            child = root.child(i)
            yield child
            yield from FolderTree._iterate(child)

    def set_all(self, checked: bool) -> None:
        state = Qt.CheckState.Checked if checked else Qt.CheckState.Unchecked
        for item in self._iterate(self.invisibleRootItem()):
            item.setCheckState(0, state)

    def apply_filter(self, text: str) -> None:
        needle = text.strip().lower()
        if not needle:
            for item in self._iterate(self.invisibleRootItem()):
                item.setHidden(False)
            return

        def visit(item: QTreeWidgetItem) -> bool:
            self_match = needle in item.text(0).lower()
            child_match = False
            for i in range(item.childCount()):
                child_match = visit(item.child(i)) or child_match
            visible = self_match or child_match
            item.setHidden(not visible)
            if self_match:
                item.setExpanded(True)
            return visible

        for i in range(self.topLevelItemCount()):
            visit(self.topLevelItem(i))


class LogView(QPlainTextEdit):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setReadOnly(True)
        self.setMaximumBlockCount(4000)
        font = QFont("monospace")
        font.setStyleHint(QFont.StyleHint.TypeWriter)
        self.setFont(font)

    def add_line(self, text: str) -> None:
        self.appendPlainText(text.rstrip())
        bar = self.verticalScrollBar()
        bar.setValue(bar.maximum())


class SearchBox(QLineEdit):
    def __init__(self, placeholder: str, parent=None):
        super().__init__(parent)
        self.setPlaceholderText(placeholder)
        self.setClearButtonEnabled(True)
