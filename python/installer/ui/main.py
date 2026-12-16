#!/usr/bin/env python3
"""Qt-мастер установки Яндекс.Диска (PyQt6)."""

from __future__ import annotations

import argparse
import os
import sys

from PyQt6.QtCore import Qt
from PyQt6.QtGui import QIcon
from PyQt6.QtWidgets import (
    QApplication,
    QMessageBox,
    QProgressDialog,
    QWizard,
)

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from engine_client import check_system  # noqa: E402
from pages import (  # noqa: E402
    PAGE_ACCESS,
    PAGE_ENV,
    PAGE_FINISH,
    PAGE_FOLDERS,
    PAGE_INSTALL,
    PAGE_LOCAL,
    PAGE_OPTIONS,
    PAGE_UNINSTALL,
    PAGE_WELCOME,
    AccessPage,
    EnvPage,
    FinishPage,
    FoldersPage,
    InstallPage,
    LocalPage,
    OptionsPage,
    UninstallPage,
    WelcomePage,
)


class Wizard(QWizard):
    def __init__(self, payload: str, prefix: str, payload_sha: str,
                 version: str, info: dict, start_uninstall: bool = False,
                 selftest: bool = False):
        super().__init__()
        self.payload = payload
        self.prefix = prefix
        self.payload_sha = payload_sha
        self.version = version
        self.info = info or {}
        self.start_uninstall = start_uninstall
        self.selftest = selftest
        self.operation = "uninstall" if start_uninstall else "install"
        self.local_root = ""
        self.mount_guard = ""
        self.folders: list[str] = []
        self.options: dict = {}
        self.install_result: dict = {}

        self.setWindowTitle("Установка Яндекс.Диска")
        self.setWizardStyle(QWizard.WizardStyle.ModernStyle)
        self.setOption(QWizard.WizardOption.NoBackButtonOnStartPage, True)
        self.setOption(QWizard.WizardOption.HaveHelpButton, False)
        self.setOption(QWizard.WizardOption.NoCancelButtonOnLastPage, True)
        self.setButtonText(QWizard.WizardButton.NextButton, "Далее")
        self.setButtonText(QWizard.WizardButton.BackButton, "Назад")
        self.setButtonText(QWizard.WizardButton.CancelButton, "Отмена")
        self.setButtonText(QWizard.WizardButton.FinishButton, "Готово")
        self.resize(860, 640)

        icon = os.path.join(payload, "share", "icons", "yd-idle.svg")
        if os.path.exists(icon):
            self.setWindowIcon(QIcon(icon))

        self.addPage(WelcomePage(self))
        self.addPage(UninstallPage(self))
        self.addPage(EnvPage(self))
        self.addPage(AccessPage(self))
        self.addPage(LocalPage(self))
        self.addPage(FoldersPage(self))
        self.addPage(OptionsPage(self))
        self.addPage(InstallPage(self))
        self.addPage(FinishPage(self))
        if start_uninstall:
            self.setStartId(PAGE_UNINSTALL)

    def set_busy(self, busy: bool) -> None:
        for role in (QWizard.WizardButton.NextButton,
                     QWizard.WizardButton.BackButton,
                     QWizard.WizardButton.CancelButton):
            button = self.button(role)
            if button is not None:
                button.setEnabled(not busy)

    def closeEvent(self, event) -> None:
        install_page = self.page(PAGE_INSTALL)
        if isinstance(install_page, InstallPage) and install_page.runner.running():
            answer = QMessageBox.question(
                self, "Установка",
                "Установка ещё идёт. Прервать и закрыть мастер?",
                QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
                QMessageBox.StandardButton.No)
            if answer != QMessageBox.StandardButton.Yes:
                event.ignore()
                return
        event.accept()


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--payload", required=True)
    parser.add_argument("--payload-sha", default="")
    parser.add_argument("--prefix", default=os.path.expanduser("~"))
    parser.add_argument("--uninstall", action="store_true")
    parser.add_argument("--selftest", metavar="DIR", default="")
    parser.add_argument("--options", action="store_true",
                        help="открыть только страницу «Параметры» (настройки)")
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    payload = os.path.abspath(args.payload)
    prefix = os.path.abspath(os.path.expanduser(args.prefix))

    if args.options:
        from settings import SettingsDialog  # noqa: PLC0415

        app = QApplication(sys.argv[:1])
        app.setApplicationName("Яндекс.Диск")
        dialog = SettingsDialog(payload, prefix)
        dialog.show()
        return app.exec()

    app = QApplication(sys.argv[:1])
    app.setApplicationName("Яндекс.Диск")
    app.setApplicationDisplayName("Установка Яндекс.Диска")

    version = "2.0.12"
    try:
        with open(os.path.join(payload, "VERSION"), encoding="utf-8") as fh:
            version = fh.read().strip() or version
    except OSError:
        pass

    progress = QProgressDialog("Проверка системы…", None, 0, 0)
    progress.setWindowTitle("Яндекс.Диск")
    progress.setWindowModality(Qt.WindowModality.ApplicationModal)
    progress.setMinimumDuration(0)
    progress.show()
    app.processEvents()
    info = check_system(payload, prefix)
    progress.close()

    if info.get("error"):
        QMessageBox.critical(None, "Проверка системы",
                             "Не удалось проверить систему:\n" + str(info["error"]))
        return 2

    wizard = Wizard(payload, prefix, args.payload_sha, version, info,
                    args.uninstall, selftest=bool(args.selftest))

    if args.selftest:
        os.makedirs(args.selftest, exist_ok=True)
        wizard.show()
        app.processEvents()
        folders_page = wizard.page(PAGE_FOLDERS)
        folders_page.loaded = True
        folders_page.tree.set_folders(
            ["Документы", "Документы/Договоры", "Изображения", "Музыка",
             "Проекты", "Проекты/2026", "Проекты/2026/Отчёты", "Архив"],
            ["Документы", "Изображения", "Проекты/2026"])
        wizard.local_root = os.path.join(prefix, "YandexDisk")
        wizard.folders = ["Документы", "Изображения", "Проекты/2026"]
        wizard.install_result = {"panelAdded": True}
        for page_id, name in ((PAGE_WELCOME, "01-welcome"),
                              (PAGE_ENV, "02-env"),
                              (PAGE_ACCESS, "03-access"),
                              (PAGE_LOCAL, "04-local"),
                              (PAGE_FOLDERS, "05-folders"),
                              (PAGE_OPTIONS, "06-options"),
                              (PAGE_FINISH, "08-finish")):
            wizard.setCurrentId(page_id)
            app.processEvents()
            wizard.grab().save(os.path.join(args.selftest, name + ".png"))
        wizard.close()
        print("selftest: скриншоты в", args.selftest)
        print("info:", {k: info.get(k) for k in ("os", "plasma6", "deps_ok", "installed")})
        return 0

    wizard.show()
    return app.exec()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
