"""Страницы Qt-мастера установки Яндекс.Диска."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile

from PyQt6.QtCore import Qt, QTimer, QUrl
from PyQt6.QtGui import QDesktopServices, QFont
from PyQt6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QCheckBox,
    QComboBox,
    QFileDialog,
    QFormLayout,
    QFrame,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QProgressBar,
    QPushButton,
    QRadioButton,
    QVBoxLayout,
    QWizard,
    QWizardPage,
)

from engine_client import EngineRunner, check_system
from widgets import DepsTable, FolderTree, LogView, SearchBox

IS_MACOS = sys.platform == "darwin"


def _app_dirs(prefix: str) -> dict:
    """Пути установки: macOS (Application Support) или Linux (~/.local, ~/.config)."""
    home = os.path.expanduser("~")
    if IS_MACOS:
        base = os.path.join(home, "Library", "Application Support", "yandex-rclone")
        return {
            "base": base,
            "bin": os.path.join(base, "bin"),
            "config_dir": base,
            "config": os.path.join(base, "config.json"),
            "state": os.path.join(base, "state"),
            "log": os.path.join(base, "state", "logs", "sync.log"),
            "rclone_conf": os.path.join(home, ".config", "rclone", "rclone.conf"),
        }
    return {
        "base": os.path.join(prefix, ".local", "share", "yandex-rclone"),
        "bin": os.path.join(prefix, ".local", "bin"),
        "config_dir": os.path.join(prefix, ".config", "yandex-rclone"),
        "config": os.path.join(prefix, ".config", "yandex-rclone", "config.json"),
        "state": os.path.join(prefix, ".local", "state", "yandex-rclone"),
        "log": os.path.join(prefix, ".local", "state", "yandex-rclone", "logs", "sync.log"),
        "rclone_conf": os.path.join(prefix, ".config", "rclone", "rclone.conf"),
    }

PAGE_WELCOME = 0
PAGE_UNINSTALL = 1
PAGE_ENV = 2
PAGE_ACCESS = 3
PAGE_LOCAL = 4
PAGE_FOLDERS = 5
PAGE_OPTIONS = 6
PAGE_INSTALL = 7
PAGE_FINISH = 8

OAUTH_CALLBACK = "http://127.0.0.1:53682/"


def version_tuple(text: str):
    parts = []
    for chunk in str(text).replace("-", ".").split("."):
        if chunk.isdigit():
            parts.append(int(chunk))
        else:
            break
    return tuple(parts) or (0,)


def open_url(url: str) -> None:
    QDesktopServices.openUrl(QUrl(url))


def copy_text(text: str) -> None:
    QApplication.clipboard().setText(text)


def hint(text: str) -> QLabel:
    label = QLabel(text)
    label.setWordWrap(True)
    label.setStyleSheet("color: #6b6b6b;")
    return label


def heading(text: str) -> QLabel:
    label = QLabel(text)
    font = QFont(label.font())
    font.setPointSize(font.pointSize() + 4)
    font.setBold(True)
    label.setFont(font)
    label.setWordWrap(True)
    return label


class WelcomePage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Яндекс.Диск на этом компьютере")
        self.setSubTitle("Мастер установит синхронизацию выбранных папок через rclone "
                         + ("и настроит индикатор в строке меню." if IS_MACOS
                            else "и настроит виджет KDE."))

        self.summary = QLabel()
        self.summary.setWordWrap(True)
        self.summary.setTextFormat(Qt.TextFormat.RichText)

        self.group = QGroupBox("Что сделать")
        self.group_layout = QVBoxLayout(self.group)

        self.note = QLabel()
        self.note.setWordWrap(True)
        self.note.setStyleSheet("color: #6b6b6b;")

        layout = QVBoxLayout(self)
        layout.setSpacing(12)
        layout.addWidget(self.summary)
        layout.addWidget(self.group)
        layout.addWidget(self.note)
        layout.addStretch(1)

        self.buttons: QButtonGroup = QButtonGroup(self)
        self.choices: dict[str, QRadioButton] = {}

    def initializePage(self) -> None:
        info = self.wizard.info
        installed = info.get("installed")
        os_name = info.get("os") or "Linux"
        desktop = "KDE Plasma 6" if info.get("plasma6") else (
            "KDE" if info.get("kde") else "другая среда")
        self.summary.setText(
            f"<b>Система:</b> {os_name}, {desktop}, {info.get('arch', '')}<br>"
            f"<b>Папка установки:</b> <code>{self.wizard.prefix}</code>")

        while self.group_layout.count():
            item = self.group_layout.takeAt(0)
            if item.widget():
                item.widget().deleteLater()
        self.buttons = QButtonGroup(self)
        self.choices = {}

        def add(key: str, text: str, checked: bool = False) -> None:
            radio = QRadioButton(text)
            radio.setChecked(checked)
            self.buttons.addButton(radio)
            self.choices[key] = radio
            self.group_layout.addWidget(radio)

        if installed:
            version = str(installed.get("version") or "неизвестна")
            when = str(installed.get("installedAt") or "")[:16].replace("T", " ")
            new_version = self.wizard.version
            self.note.setText(
                f"Установлена версия <b>{version}</b>"
                + (f" ({when})" if when else "") + ".<br>"
                f"В установщике — версия <b>{new_version}</b>.")
            newer = version_tuple(new_version) > version_tuple(version)
            if newer:
                add("update", "Обновить, сохранив настройки и историю синхронизации", True)
            else:
                add("update", "Переустановить (проверить и обновить файлы)", True)
            add("reinstall", "Удалить и установить заново с чистыми настройками")
            add("uninstall", "Только удалить программу")
        else:
            if installed is None and self.wizard.info.get("deps_ok") is False:
                pass
            add("install", "Установить Яндекс.Диск", True)
            self.note.setText(
                "Программа не установлена. Понадобится доступ к аккаунту "
                "Яндекс.Диска — вход откроется в браузере.")

        if self.wizard.start_uninstall:
            self.choices.get("uninstall", next(iter(self.choices.values()))).setChecked(True)

    def nextId(self) -> int:
        for key, radio in self.choices.items():
            if radio.isChecked():
                self.wizard.operation = key
                break
        if self.wizard.operation == "uninstall":
            return PAGE_UNINSTALL
        return PAGE_ENV


class UninstallPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Удаление программы")
        self.setSubTitle("Файлы программы, служба и "
                         + ("индикатор будут удалены. Данные можно сохранить."
                            if IS_MACOS else "виджет будут удалены. Данные можно сохранить."))

        self.info = QLabel()
        self.info.setWordWrap(True)

        self.purge_settings = QCheckBox("Удалить настройки подключения (rclone.conf, config.json)")
        self.purge_state = QCheckBox("Удалить историю синхронизации и журналы")
        self.purge_local = QCheckBox("Удалить локальную копию папок облака")

        self.start_btn = QPushButton("Удалить программу")
        self.status = QLabel()
        self.status.setWordWrap(True)
        self.log = LogView()
        self.log.setMinimumHeight(120)

        actions = QHBoxLayout()
        actions.addWidget(self.start_btn)
        actions.addStretch(1)

        layout = QVBoxLayout(self)
        layout.addWidget(self.info)
        layout.addWidget(self.purge_settings)
        layout.addWidget(self.purge_state)
        layout.addWidget(self.purge_local)
        layout.addLayout(actions)
        layout.addWidget(self.status)
        layout.addWidget(self.log, 1)

        self.runner = EngineRunner(wizard.payload, wizard.prefix, self)
        self.runner.stage_event.connect(self._on_event)
        self.runner.log.connect(self.log.add_line)
        self.runner.finished.connect(self._on_finished)
        self.start_btn.clicked.connect(self._start)
        self.done = False

    def initializePage(self) -> None:
        cfg = self.wizard.info.get("config") or {}
        root = cfg.get("localRoot") or ""
        dirs = _app_dirs(self.wizard.prefix)
        tail = "пункт Finder и индикатор" if IS_MACOS else "пункт меню и виджет панели"
        self.info.setText(
            f"Будут удалены: программа в <code>{dirs['bin']}</code>, "
            f"служба, {tail}."
            + (f"<br>Локальная папка: <code>{root}</code>" if root else ""))
        self.purge_local.setEnabled(bool(root))
        self.purge_local.setText(
            f"Удалить локальную копию папок облака ({root})" if root
            else "Удалить локальную копию папок облака")
        self.start_btn.setEnabled(True)
        self.done = False
        self.wizard.button(QWizard.WizardButton.NextButton).setEnabled(False)

    def _start(self) -> None:
        if QMessageBox.question(
                self, "Удаление",
                "Удалить программу? Это действие нельзя отменить.",
                QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
                QMessageBox.StandardButton.No) != QMessageBox.StandardButton.Yes:
            return
        self.log.clear()
        self.start_btn.setEnabled(False)
        self.status.setText("Удаление…")
        self.runner.run("uninstall", ["--keep-data"])

    def _on_event(self, event: dict) -> None:
        if event.get("event") == "step":
            self.status.setText(str(event.get("text") or ""))

    def _on_finished(self, ok: bool, tail: str) -> None:
        if ok:
            # Настройки/история/копии удаляем только по явным галочкам,
            # чтобы не задеть данные пользователя.
            import json

            dirs = _app_dirs(self.wizard.prefix)
            cfg_path = dirs["config"]
            local_root = ""
            try:
                with open(cfg_path, encoding="utf-8") as fh:
                    local_root = str(json.load(fh).get("localRoot") or "")
            except Exception:
                pass
            removed = []
            if self.purge_settings.isChecked():
                for path in (dirs["config_dir"], dirs["rclone_conf"]):
                    try:
                        if os.path.isdir(path):
                            shutil.rmtree(path)
                        elif os.path.exists(path):
                            os.unlink(path)
                        removed.append(path)
                    except OSError:
                        pass
            if self.purge_state.isChecked():
                try:
                    shutil.rmtree(dirs["state"])
                    removed.append("история")
                except OSError:
                    pass
            if self.purge_local.isChecked() and local_root and os.path.isdir(local_root):
                if QMessageBox.warning(
                        self, "Локальная копия",
                        f"Удалить папку {local_root} со всеми файлами?",
                        QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
                        QMessageBox.StandardButton.No) == QMessageBox.StandardButton.Yes:
                    try:
                        shutil.rmtree(local_root)
                        removed.append(local_root)
                    except OSError:
                        pass
            self.done = True
            self.status.setText("Программа удалена." + (
                " Данные: " + ", ".join(removed) if removed else " Настройки сохранены."))
            self.status.setStyleSheet("color: #1e8449;")
            self.wizard.operation = "uninstall"
            self.wizard.button(QWizard.WizardButton.NextButton).setEnabled(True)
        else:
            self.status.setText("Ошибка: " + tail)
            self.status.setStyleSheet("color: #c0392b;")
            self.start_btn.setEnabled(True)

    def nextId(self) -> int:
        return PAGE_FINISH


class EnvPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Проверка системы")
        self.setSubTitle("Установщик проверит компоненты и предложит поставить недостающие.")

        self.table = DepsTable()
        self.summary = QLabel()
        self.summary.setWordWrap(True)

        self.auto = QCheckBox("Установить недостающие компоненты автоматически "
                              "(понадобится пароль администратора)")
        self.auto.setChecked(True)
        self.install_btn = QPushButton("Установить недостающие")
        self.recheck_btn = QPushButton("Проверить снова")

        buttons = QHBoxLayout()
        buttons.addWidget(self.install_btn)
        buttons.addWidget(self.recheck_btn)
        buttons.addStretch(1)

        self.log = LogView()
        self.log.setMinimumHeight(90)
        self.log.setVisible(False)

        layout = QVBoxLayout(self)
        layout.addWidget(self.table, 1)
        layout.addWidget(self.summary)
        layout.addWidget(self.auto)
        layout.addLayout(buttons)
        layout.addWidget(self.log)

        self.runner = EngineRunner(wizard.payload, wizard.prefix, self)
        self.runner.stage_event.connect(self._on_event)
        self.runner.log.connect(self._log)
        self.runner.finished.connect(self._on_finished)

        self.install_btn.clicked.connect(self._install_missing)
        self.recheck_btn.clicked.connect(self._recheck)
        self._proceed = False

    def initializePage(self) -> None:
        self._apply(self.wizard.info)

    def _apply(self, info: dict) -> None:
        deps = info.get("deps") or []
        self.table.set_deps(deps)
        missing = [d for d in deps if d.get("required") and not d.get("ok")]
        optional = [d for d in deps if not d.get("required") and not d.get("ok")]
        if missing:
            names = ", ".join(str(d.get("title")) for d in missing)
            self.summary.setText(f"<b style='color:#c0392b'>Не хватает обязательного:</b> {names}")
        elif optional:
            self.summary.setText("Все обязательные компоненты на месте. "
                                 "Необязательные можно не ставить.")
        else:
            self.summary.setText("<b style='color:#1e8449'>Всё готово.</b>")
        self.install_btn.setEnabled(bool(missing or optional))

    def validatePage(self) -> bool:
        if getattr(self.wizard, "selftest", False):
            return True
        deps = self.wizard.info.get("deps") or []
        missing = [d for d in deps if d.get("required") and not d.get("ok")]
        if missing:
            names = ", ".join(str(d.get("title")) for d in missing)
            if self.auto.isChecked():
                self._proceed = True
                self._install_missing()
                QMessageBox.information(
                    self, "Недостающие компоненты",
                    f"Сейчас будут установлены: {names}.\n"
                    "После установки мастер продолжит автоматически.")
            else:
                QMessageBox.warning(
                    self, "Недостающие компоненты",
                    f"Не хватает: {names}.\nУстановите их кнопкой "
                    "«Установить недостающие» или отметьте автоматическую установку.")
            return False
        return True

    def _install_missing(self) -> None:
        self.log.setVisible(True)
        self.log.clear()
        self.install_btn.setEnabled(False)
        self.recheck_btn.setEnabled(False)
        self.summary.setText("Установка компонентов…")
        self.runner.run("deps")

    def _recheck(self) -> None:
        QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)
        try:
            info = check_system(self.wizard.payload, self.wizard.prefix)
        finally:
            QApplication.restoreOverrideCursor()
        if info.get("error"):
            QMessageBox.warning(self, "Проверка", info["error"])
            return
        self.wizard.info = info
        self._apply(info)

    def _on_event(self, event: dict) -> None:
        if event.get("event") == "step":
            self.summary.setText(str(event.get("text") or ""))

    def _log(self, text: str) -> None:
        self.log.add_line(text)

    def _on_finished(self, ok: bool, tail: str) -> None:
        self.recheck_btn.setEnabled(True)
        if not ok:
            self._proceed = False
            self.summary.setText("<b style='color:#c0392b'>Не удалось установить компоненты:</b> " + tail)
            self.install_btn.setEnabled(True)
            return
        self._recheck()
        if self._proceed and (self.wizard.info.get("deps_ok")):
            self._proceed = False
            QTimer.singleShot(0, self.wizard.next)
        else:
            self._proceed = False

    def nextId(self) -> int:
        return PAGE_ACCESS


class AccessPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Подключение к Яндекс.Диску")
        self.setSubTitle("Вход выполняется в браузере; пароль вводится только на сайте Яндекса.")

        self.keep_radio = QRadioButton("Оставить текущее подключение")
        self.builtin_radio = QRadioButton("Войти через OAuth (встроенное приложение rclone)")
        self.custom_radio = QRadioButton("Войти через своё приложение Яндекс ID")
        self.webdav_radio = QRadioButton("WebDAV (логин и пароль приложения)")

        self.group = QButtonGroup(self)
        for radio in (self.keep_radio, self.builtin_radio, self.custom_radio, self.webdav_radio):
            self.group.addButton(radio)

        # --- своё приложение ---
        self.custom_box = QGroupBox("Своё приложение Яндекс ID")
        form = QFormLayout(self.custom_box)
        self.client_id = QLineEdit()
        self.client_secret = QLineEdit()
        self.client_secret.setEchoMode(QLineEdit.EchoMode.Password)
        callback = QLineEdit(OAUTH_CALLBACK)
        callback.setReadOnly(True)
        copy_btn = QPushButton("Копировать")
        copy_btn.clicked.connect(lambda: copy_text(OAUTH_CALLBACK))
        open_btn = QPushButton("Создать приложение…")
        open_btn.clicked.connect(lambda: open_url("https://oauth.yandex.ru/client/new/"))
        row = QHBoxLayout()
        row.addWidget(callback, 1)
        row.addWidget(copy_btn)
        row.addWidget(open_btn)
        form.addRow("Client ID:", self.client_id)
        form.addRow("Client secret:", self.client_secret)
        form.addRow("Callback URI:", row)
        form.addRow(hint("Доступ к Яндекс.Диску: чтение, запись, информация о диске."))

        # --- WebDAV ---
        self.webdav_box = QGroupBox("WebDAV")
        wform = QFormLayout(self.webdav_box)
        self.login = QLineEdit()
        self.password = QLineEdit()
        self.password.setEchoMode(QLineEdit.EchoMode.Password)
        pass_btn = QPushButton("Пароли приложений…")
        pass_btn.clicked.connect(lambda: open_url("https://id.yandex.ru/security/app-passwords"))
        wform.addRow("Логин Яндекс ID:", self.login)
        wform.addRow("Пароль приложения:", self.password)
        wform.addRow(pass_btn)
        wform.addRow(hint("Через WebDAV публичные ссылки недоступны — для них нужен OAuth."))

        self.connect_btn = QPushButton("Подключить")
        self.connect_btn.setMaximumWidth(220)
        self.status = QLabel("Проверка подключения…")
        self.status.setWordWrap(True)
        self.log = LogView()
        self.log.setMinimumHeight(90)
        self.log.setVisible(False)

        layout = QVBoxLayout(self)
        layout.addWidget(self.keep_radio)
        layout.addWidget(self.builtin_radio)
        layout.addWidget(self.custom_radio)
        layout.addWidget(self.custom_box)
        layout.addWidget(self.webdav_radio)
        layout.addWidget(self.webdav_box)
        connect_row = QHBoxLayout()
        connect_row.addWidget(self.connect_btn)
        connect_row.addStretch(1)
        layout.addLayout(connect_row)
        layout.addWidget(self.status)
        layout.addWidget(self.log)

        self.custom_box.setVisible(False)
        self.webdav_box.setVisible(False)
        for radio in (self.keep_radio, self.builtin_radio, self.custom_radio, self.webdav_radio):
            radio.toggled.connect(self._update_boxes)
        self.connect_btn.clicked.connect(self._connect)
        self.builtin_radio.setChecked(True)

        self.runner = EngineRunner(wizard.payload, wizard.prefix, self)
        self.runner.stage_event.connect(self._on_event)
        self.runner.log.connect(self._log)
        self.runner.finished.connect(self._on_finished)
        self.access_ready = False
        self.checking = False

    def initializePage(self) -> None:
        configured = bool(self.wizard.info.get("access"))
        self.keep_radio.setVisible(configured)
        if configured:
            self.keep_radio.setChecked(True)
            self.access_ready = True
            self.status.setText("Подключение уже настроено. Можно оставить его или выбрать другой способ.")
            self.status.setStyleSheet("color: #1e8449;")
            # Проверяем токен в фоне: он мог истечь.
            self._verify_existing()
        else:
            self.access_ready = False
            self.builtin_radio.setChecked(True)
            self.status.setText("Аккаунт ещё не подключён — выберите способ входа.")
            self.status.setStyleSheet("color: #6b6b6b;")
        self._update_boxes()

    def _verify_existing(self) -> None:
        if self.checking:
            return
        self.checking = True
        self.runner.run("access")

    def _update_boxes(self) -> None:
        self.custom_box.setVisible(self.custom_radio.isChecked())
        self.webdav_box.setVisible(self.webdav_radio.isChecked())
        if self.keep_radio.isChecked():
            self.connect_btn.setVisible(False)
        else:
            self.connect_btn.setVisible(True)

    def _connect(self) -> None:
        self.log.setVisible(True)
        self.log.clear()
        self.connect_btn.setEnabled(False)
        self.status.setStyleSheet("color: #6b6b6b;")
        if self.custom_radio.isChecked():
            if not self.client_id.text().strip() or not self.client_secret.text().strip():
                QMessageBox.warning(self, "OAuth", "Введите Client ID и Client secret.")
                self.connect_btn.setEnabled(True)
                return
            self.status.setText("Ожидание входа в браузере… Разрешите доступ и вернитесь сюда.")
            self.runner.run("oauth", [
                "--oauth-mode", "custom",
                "--client-id", self.client_id.text().strip(),
                "--client-secret", self.client_secret.text().strip(),
            ])
        elif self.webdav_radio.isChecked():
            if not self.login.text().strip() or not self.password.text():
                QMessageBox.warning(self, "WebDAV", "Введите логин и пароль приложения.")
                self.connect_btn.setEnabled(True)
                return
            self.status.setText("Подключение через WebDAV…")
            self.runner.run("webdav", env={
                "YD_WEBDAV_LOGIN": self.login.text().strip(),
                "YD_WEBDAV_PASSWORD": self.password.text(),
            })
        else:
            self.status.setText("Ожидание входа в браузере… Разрешите доступ и вернитесь сюда.")
            self.runner.run("oauth", ["--oauth-mode", "builtin"])

    def _log(self, text: str) -> None:
        self.log.add_line(text)

    def _on_event(self, event: dict) -> None:
        name = event.get("event")
        if name == "step":
            self.status.setText(str(event.get("text") or ""))
        elif name == "oauth-wait":
            self.status.setText(str(event.get("text") or "Ожидание браузера…"))

    def _on_finished(self, ok: bool, tail: str) -> None:
        self.connect_btn.setEnabled(True)
        self.checking = False
        if ok:
            self.access_ready = True
            self.wizard.info["access"] = True
            self.status.setText("Подключение работает.")
            self.status.setStyleSheet("color: #1e8449;")
        else:
            if self.keep_radio.isChecked():
                self.status.setText(
                    "Текущее подключение не отвечает. Выберите способ входа и подключитесь заново.")
                self.keep_radio.setChecked(False)
                self.builtin_radio.setChecked(True)
                self.access_ready = False
            else:
                self.access_ready = False
                self.status.setText("Не удалось подключиться: " + tail)
            self.status.setStyleSheet("color: #c0392b;")

    def validatePage(self) -> bool:
        if getattr(self.wizard, "selftest", False):
            return True
        if self.keep_radio.isChecked():
            self.access_ready = True
        if not self.access_ready:
            QMessageBox.warning(self, "Подключение",
                                "Сначала подключите аккаунт Яндекс.Диска.")
            return False
        return True

    def nextId(self) -> int:
        return PAGE_LOCAL


class LocalPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Локальная папка")
        self.setSubTitle("В этой папке будет храниться копия выбранных папок облака.")

        self.path = QLineEdit()
        self.path.setPlaceholderText("например, ~/YandexDisk")
        browse = QPushButton("Выбрать…")
        browse.clicked.connect(self._browse)
        row = QHBoxLayout()
        row.addWidget(self.path, 1)
        row.addWidget(browse)

        self.mount = QLineEdit()
        self.mount.setPlaceholderText("необязательно: /mnt/disk")
        self.mount.textChanged.connect(self._update_free)

        self.free = QLabel()
        self.free.setWordWrap(True)

        layout = QVBoxLayout(self)
        layout.addWidget(QLabel("Папка синхронизации:"))
        layout.addLayout(row)
        layout.addWidget(hint("Если папка лежит на отдельном диске, укажите точку монтирования — "
                              "демон не начнёт работу, пока диск не смонтирован."))
        layout.addWidget(QLabel("Точка монтирования (необязательно):"))
        layout.addWidget(self.mount)
        layout.addWidget(self.free)
        layout.addStretch(1)

    def initializePage(self) -> None:
        cfg = self.wizard.info.get("config") or {}
        default = cfg.get("localRoot") or os.path.join(os.path.expanduser("~"), "YandexDisk")
        if not self.path.text().strip():
            self.path.setText(default)
        self._update_free()

    def _browse(self) -> None:
        start = os.path.expanduser(self.path.text().strip() or "~")
        chosen = QFileDialog.getExistingDirectory(self, "Локальная папка синхронизации", start)
        if chosen:
            self.path.setText(chosen)
            self._update_free()

    def _update_free(self) -> None:
        raw = self.path.text().strip()
        if not raw:
            self.free.setText("")
            return
        path = os.path.abspath(os.path.expanduser(raw))
        probe = path
        while probe and not os.path.exists(probe):
            probe = os.path.dirname(probe)
        try:
            usage = shutil.disk_usage(probe or "/")
            gb = usage.free / 2**30
            self.free.setText(f"Свободно на диске: {gb:.1f} ГБ")
            self.free.setStyleSheet("color: #1e8449;" if gb > 2 else "color: #c0392b;")
        except OSError:
            self.free.setText("")

    def validatePage(self) -> bool:
        if getattr(self.wizard, "selftest", False):
            return True
        raw = self.path.text().strip()
        if not raw:
            QMessageBox.warning(self, "Локальная папка", "Выберите папку.")
            return False
        path = os.path.abspath(os.path.expanduser(raw))
        home = os.path.abspath(os.path.expanduser("~"))
        if path in ("/", home):
            QMessageBox.warning(self, "Локальная папка",
                                "Выберите отдельную папку, а не корень или домашний каталог целиком.")
            return False
        try:
            os.makedirs(path, exist_ok=True)
        except OSError as exc:
            QMessageBox.warning(self, "Локальная папка", f"Не удалось создать папку:\n{exc}")
            return False
        if not os.access(path, os.W_OK):
            QMessageBox.warning(self, "Локальная папка", "Нет прав на запись в эту папку.")
            return False
        mount = self.mount.text().strip()
        if mount and not os.path.ismount(os.path.expanduser(mount)):
            QMessageBox.information(
                self, "Точка монтирования",
                "Сейчас эта точка не смонтирована. Демон будет ждать монтирования — это нормально.")
        self.wizard.local_root = path
        self.wizard.mount_guard = os.path.expanduser(mount) if mount else ""
        return True

    def nextId(self) -> int:
        return PAGE_FOLDERS


class FoldersPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Папки облака")
        self.setSubTitle("Отметьте папки, которые синхронизировать. Вложенные папки тоже доступны.")

        self.search = SearchBox("Поиск по папкам…")
        self.tree = FolderTree()
        self.status = QLabel("Загрузка списка папок…")
        self.status.setWordWrap(True)

        refresh = QPushButton("Обновить из облака")
        all_btn = QPushButton("Выбрать все")
        none_btn = QPushButton("Снять все")
        buttons = QHBoxLayout()
        buttons.addWidget(refresh)
        buttons.addWidget(all_btn)
        buttons.addWidget(none_btn)
        buttons.addStretch(1)

        layout = QVBoxLayout(self)
        layout.addLayout(buttons)
        layout.addWidget(self.search)
        layout.addWidget(self.tree, 1)
        layout.addWidget(self.status)

        self.search.textChanged.connect(self.tree.apply_filter)
        refresh.clicked.connect(self._load)
        all_btn.clicked.connect(lambda: self.tree.set_all(True))
        none_btn.clicked.connect(lambda: self.tree.set_all(False))

        self.runner = EngineRunner(wizard.payload, wizard.prefix, self)
        self.runner.stage_event.connect(self._on_event)
        self.runner.log.connect(self._log)
        self.runner.finished.connect(self._on_finished)
        self.loaded = False
        self.loading = False

    def initializePage(self) -> None:
        if not self.loaded:
            self._load()

    def _load(self) -> None:
        if self.loading:
            return
        self.loading = True
        self.status.setText("Загрузка списка папок из облака…")
        self.status.setStyleSheet("color: #6b6b6b;")
        self.runner.run("folders")

    def _log(self, text: str) -> None:
        self.status.setText(text[-300:])

    def _on_event(self, event: dict) -> None:
        if event.get("event") == "folders":
            items = event.get("items") or []
            cfg = self.wizard.info.get("config") or {}
            chosen = cfg.get("folders") or []
            self.tree.set_folders(items, chosen)
            self.loaded = True
            count = len(items)
            self.status.setText(f"Найдено папок: {count}. Отметьте нужные.")
            self.status.setStyleSheet("color: #1e8449;" if count else "color: #c0392b;")

    def _on_finished(self, ok: bool, tail: str) -> None:
        self.loading = False
        if not ok:
            self.status.setText("Не удалось получить список папок: " + tail)
            self.status.setStyleSheet("color: #c0392b;")

    def validatePage(self) -> bool:
        if getattr(self.wizard, "selftest", False):
            return True
        folders = self.tree.checked_folders()
        if not folders:
            QMessageBox.warning(self, "Папки облака",
                                "Отметьте хотя бы одну папку для синхронизации.")
            return False
        self.wizard.folders = folders
        return True

    def nextId(self) -> int:
        return PAGE_OPTIONS


class OptionsPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Параметры")
        self.setSubTitle("Как часто синхронизировать и что установить в систему.")

        self.interval = QComboBox()
        for minutes in (5, 10, 15, 30, 60):
            self.interval.addItem(f"{minutes} минут", minutes * 60)

        conflict_box = QGroupBox("Конфликты")
        self.conflict_auto = QRadioButton("Разрешать автоматически: побеждает более свежий файл")
        self.conflict_keep = QRadioButton("Не разрешать: сохранять обе копии рядом")
        self.conflict_auto.setChecked(True)
        cfl = QVBoxLayout(conflict_box)
        cfl.addWidget(self.conflict_auto)
        cfl.addWidget(self.conflict_keep)

        integration = QGroupBox("Интеграция")
        self.autostart = QCheckBox("Запускать синхронизацию при входе в систему")
        self.panel = QCheckBox("Показывать индикатор «Яндекс.Диск» в строке меню"
                               if IS_MACOS else
                               "Добавить виджет «Яндекс.Диск» в панель Plasma")
        self.dolphin = QCheckBox("Пункт «Яндекс.Диск — ссылка» в Finder (публичные ссылки)"
                                 if IS_MACOS else
                                 "Пункт «Яндекс.Диск» в контекстном меню Dolphin (публичные ссылки)")
        self.shortcut = QCheckBox("Создать ярлык на рабочем столе")
        self.autostart.setChecked(True)
        self.panel.setChecked(bool((wizard.info.get("plasma6"))) or IS_MACOS)
        self.dolphin.setChecked(True)
        ifl = QVBoxLayout(integration)
        for box in (self.autostart, self.panel, self.dolphin, self.shortcut):
            ifl.addWidget(box)

        row = QHBoxLayout()
        row.addWidget(QLabel("Интервал проверки:"))
        row.addWidget(self.interval)
        row.addStretch(1)

        layout = QVBoxLayout(self)
        layout.addLayout(row)
        layout.addWidget(conflict_box)
        layout.addWidget(integration)
        layout.addWidget(hint("При смене локальной папки история синхронизации будет сброшена."))
        layout.addStretch(1)

    def initializePage(self) -> None:
        cfg = self.wizard.info.get("config") or {}
        seconds = int(cfg.get("intervalSeconds") or 600)
        index = self.interval.findData(seconds)
        self.interval.setCurrentIndex(index if index >= 0 else 1)
        resolve = str(cfg.get("conflictResolve") or "none")
        self.conflict_auto.setChecked(resolve != "none")
        self.conflict_keep.setChecked(resolve == "none")
        integ = cfg.get("integration") or {}
        if integ:
            self.autostart.setChecked(integ.get("autostart", "on") != "off")
            self.panel.setChecked(integ.get("panelWidget", "on") != "off"
                                  and (IS_MACOS or bool(self.wizard.info.get("plasma6"))))
            self.dolphin.setChecked(integ.get("dolphin", "on") != "off")
            self.shortcut.setChecked(bool(integ.get("desktopShortcut")))

    def validatePage(self) -> bool:
        if getattr(self.wizard, "selftest", False):
            return True
        self.wizard.options = {
            "interval": int(self.interval.currentData()),
            "conflict": "newer" if self.conflict_auto.isChecked() else "none",
            "autostart": "on" if self.autostart.isChecked() else "off",
            "panel": "on" if self.panel.isChecked() else "off",
            "dolphin": "on" if self.dolphin.isChecked() else "off",
            "shortcut": self.shortcut.isChecked(),
        }
        return True

    def nextId(self) -> int:
        return PAGE_INSTALL


class InstallPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Установка")
        self.setSubTitle("Установщик копирует файлы и настраивает "
                         + ("службу и индикатор." if IS_MACOS
                            else "службу и виджет."))

        self.status = QLabel("Подготовка…")
        self.status.setWordWrap(True)
        self.progress = QProgressBar()
        self.progress.setRange(0, 0)
        self.progress.setTextVisible(False)
        self.log = LogView()

        self.retry = QPushButton("Повторить")
        self.retry.setVisible(False)
        self.retry.clicked.connect(self._start)

        layout = QVBoxLayout(self)
        layout.addWidget(self.status)
        layout.addWidget(self.progress)
        layout.addWidget(self.log, 1)
        layout.addWidget(self.retry)

        self.runner = EngineRunner(wizard.payload, wizard.prefix, self)
        self.runner.stage_event.connect(self._on_event)
        self.runner.log.connect(self.log.add_line)
        self.runner.finished.connect(self._on_finished)

        self.step = "idle"
        self.failed = False
        self.done = False
        self.folders_file = ""

    def initializePage(self) -> None:
        if self.done:
            return
        self.failed = False
        self.retry.setVisible(False)
        self.progress.setVisible(True)
        self.log.clear()
        self.wizard.set_busy(True)
        QTimer.singleShot(0, self._start)

    def _start(self) -> None:
        self.retry.setVisible(False)
        self.failed = False
        self.wizard.set_busy(True)
        self.progress.setVisible(True)
        if not self.wizard.info.get("deps_ok"):
            self.step = "deps"
            self.status.setText("Установка недостающих компонентов…")
            self.runner.run("deps")
            return
        self._start_install()

    def _start_install(self) -> None:
        self.step = "install"
        self.status.setText("Установка программы…")
        opts = self.wizard.options
        fd, path = tempfile.mkstemp(prefix="yd-folders-", suffix=".txt")
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write("\n".join(self.wizard.folders) + "\n")
        self.folders_file = path
        args = [
            "--local-root", self.wizard.local_root,
            "--folders-file", path,
            "--interval", str(max(1, opts["interval"] // 60)),
            "--conflict", opts["conflict"],
            "--autostart", opts["autostart"],
            "--panel-widget", opts["panel"],
            "--dolphin", opts["dolphin"],
            "--skip-deps", "--skip-rclone",
        ]
        if self.wizard.mount_guard:
            args += ["--mount-point", self.wizard.mount_guard]
        if opts["shortcut"]:
            args.append("--desktop-shortcut")
        if self.wizard.operation == "reinstall":
            args.append("--clean-config")
        if self.wizard.payload_sha:
            args += ["--payload-sha", self.wizard.payload_sha]
        self.runner.run("install", args)

    def _on_event(self, event: dict) -> None:
        name = event.get("event")
        if name == "step":
            self.status.setText(str(event.get("text") or ""))
        elif name == "log":
            self.log.add_line(str(event.get("text") or ""))
        elif name == "done" and event.get("ok"):
            self.wizard.install_result = event

    def _on_finished(self, ok: bool, tail: str) -> None:
        if ok and self.step == "deps":
            self.status.setText("Компоненты установлены. Продолжаю…")
            self._start_install()
            return
        if self.folders_file and os.path.exists(self.folders_file):
            try:
                os.unlink(self.folders_file)
            except OSError:
                pass
            self.folders_file = ""
        if ok:
            self.done = True
            self.progress.setVisible(False)
            self.status.setText("Готово.")
            self.status.setStyleSheet("color: #1e8449;")
            self.wizard.set_busy(False)
            QTimer.singleShot(400, self.wizard.next)
        else:
            self.failed = True
            self.progress.setVisible(False)
            self.status.setText("Ошибка установки: " + tail)
            self.status.setStyleSheet("color: #c0392b;")
            self.retry.setVisible(True)
            self.wizard.set_busy(False)

    def nextId(self) -> int:
        return PAGE_FINISH


class FinishPage(QWizardPage):
    def __init__(self, wizard: "Wizard"):
        super().__init__()
        self.wizard = wizard
        self.setTitle("Готово")
        self.setFinalPage(True)

        self.text = QLabel()
        self.text.setWordWrap(True)
        self.text.setTextFormat(Qt.TextFormat.RichText)

        buttons = QHBoxLayout()
        self.settings_btn = QPushButton("Открыть настройки")
        self.folder_btn = QPushButton("Открыть папку")
        self.log_btn = QPushButton("Журнал")
        for btn in (self.settings_btn, self.folder_btn, self.log_btn):
            buttons.addWidget(btn)

        layout = QVBoxLayout(self)
        layout.addWidget(self.text)
        layout.addLayout(buttons)
        layout.addStretch(1)

        self.settings_btn.clicked.connect(self._open_settings)
        self.folder_btn.clicked.connect(self._open_folder)
        self.log_btn.clicked.connect(self._open_log)

    def initializePage(self) -> None:
        if self.wizard.operation == "uninstall":
            self.text.setText("<h3>Программа удалена</h3>"
                              "<p>Файлы, служба и виджет удалены. "
                              "Сохранённые настройки остались на месте.</p>")
            for btn in (self.settings_btn, self.folder_btn, self.log_btn):
                btn.setVisible(False)
            return
        result = self.wizard.install_result or {}
        folders = self.wizard.folders or []
        if IS_MACOS:
            panel_label = "Индикатор в строке меню"
            panel = "запущен" if result.get("panelAdded") else "запустите вручную"
        else:
            panel_label = "Виджет KDE"
            panel = "добавлен в панель" if result.get("panelAdded") else "можно добавить вручную"
        self.text.setText(
            "<h3>Установка завершена</h3>"
            f"<p><b>Версия:</b> {self.wizard.version}<br>"
            f"<b>Локальная папка:</b> <code>{self.wizard.local_root}</code><br>"
            f"<b>Папок облака:</b> {len(folders)}<br>"
            f"<b>{panel_label}:</b> {panel}</p>"
            "<p>Синхронизация уже запущена. Первый проход может занять несколько минут.</p>")
        self.folder_btn.setVisible(bool(self.wizard.local_root))

    def _control(self, *args: str) -> None:
        bin_path = os.path.join(_app_dirs(self.wizard.prefix)["bin"], "yandex-rclone-control")
        if not os.path.exists(bin_path):
            QMessageBox.information(self, "Настройки", "Утилита управления не найдена.")
            return
        subprocess.Popen([sys.executable, bin_path, *args],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True)

    def _open_settings(self) -> None:
        self._control("settings")

    def _open_folder(self) -> None:
        if self.wizard.local_root:
            open_url(QUrl.fromLocalFile(self.wizard.local_root).toString())

    def _open_log(self) -> None:
        log = _app_dirs(self.wizard.prefix)["log"]
        if os.path.exists(log):
            open_url(QUrl.fromLocalFile(log).toString())
        else:
            QMessageBox.information(self, "Журнал", "Журнал появится после первого прохода синхронизации.")

    def nextId(self) -> int:
        return -1
