#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Платформенные обёртки для yandex-rclone (Linux / macOS / Windows).

Сюда вынесено всё, что зависит от ОС, чтобы ядро (sync/control/link) не
содержало платформенных веток:

  * FileLock        — эксклюзивная блокировка (fcntl / msvcrt);
  * service_control — systemctl --user / launchctl / процесс+реестр;
  * notify          — notify-send / osascript / PowerShell;
  * copy_to_clipboard — wl-copy/xclip/xsel / pbcopy / Set-Clipboard;
  * open_path       — xdg-open/gio / open / os.startfile;
  * local_fs_type   — /proc/mounts, на Windows всегда ntfs;
  * install_signal_handlers — SIGTERM (если есть) + SIGINT;
  * config_dir/state_dir — каталоги настроек и состояния по ОС.

Модуль импортируется скриптами из того же каталога (`import yandex_rclone_platform`).
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

IS_WINDOWS = os.name == "nt"
IS_MACOS = sys.platform == "darwin"
IS_LINUX = sys.platform.startswith("linux")

# Подавление консольных окон дочерних процессов (Windows).
# Все компоненты собраны как GUI (PyInstaller --windowed). Когда такой процесс
# запускает консольную программу (rclone.exe, taskkill, powershell, msg),
# Windows создаёт НОВОЕ окно консоли на каждый вызов. Такие окна ещё и получают
# события Ctrl+C/закрытия, из-за чего rclone умирал с 0xC000013A
# (STATUS_CONTROL_C_EXIT), а демон перезапускал проход — «куча консолей» и тормоза.
# CREATE_NO_WINDOW отключает и окно, и эти события.
if IS_WINDOWS:
    _CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
    _orig_popen_init = subprocess.Popen.__init__

    def _popen_no_window(self, *args, **kwargs):
        if not kwargs.get("creationflags"):
            kwargs["creationflags"] = _CREATE_NO_WINDOW
        return _orig_popen_init(self, *args, **kwargs)

    subprocess.Popen.__init__ = _popen_no_window

HOME = Path.home()
APP = "Яндекс.Диск"
LAUNCHD_LABEL = "com.yandex.rclone"


# ---------- каталоги ----------

def config_dir() -> Path:
    if IS_WINDOWS:
        base = os.environ.get("APPDATA") or (HOME / "AppData" / "Roaming")
        return Path(base) / "yandex-rclone"
    if IS_MACOS:
        return HOME / "Library" / "Application Support" / "yandex-rclone"
    return Path(os.environ.get("XDG_CONFIG_HOME", HOME / ".config")) / "yandex-rclone"


def state_dir() -> Path:
    if IS_WINDOWS:
        base = os.environ.get("LOCALAPPDATA") or (HOME / "AppData" / "Local")
        return Path(base) / "yandex-rclone"
    if IS_MACOS:
        return HOME / "Library" / "Application Support" / "yandex-rclone" / "state"
    return Path(os.environ.get("XDG_STATE_HOME", HOME / ".local" / "state")) / "yandex-rclone"


def rclone_config() -> Path:
    if IS_WINDOWS:
        base = os.environ.get("APPDATA") or (HOME / "AppData" / "Roaming")
        return Path(base) / "rclone" / "rclone.conf"
    return Path(os.environ.get("RCLONE_CONFIG") or (HOME / ".config" / "rclone" / "rclone.conf"))


def share_dir() -> Path:
    """Каталог данных программы (иконки, резервные копии, метаданные установки)."""
    if IS_WINDOWS:
        return config_dir()
    if IS_MACOS:
        return HOME / "Library" / "Application Support" / "yandex-rclone"
    return Path(os.environ.get("XDG_DATA_HOME", HOME / ".local" / "share")) / "yandex-rclone"


def bindir() -> Path:
    """Каталог исполняемых скриптов программы.

    Linux — `~/.local/bin` (как ставит .run); macOS/Windows — `share_dir()/bin`.
    Используется macOS-движком `engine.py` и LaunchAgent-шаблонами.
    """
    if IS_MACOS or IS_WINDOWS:
        return share_dir() / "bin"
    return HOME / ".local" / "bin"


def have(program: str) -> bool:
    return shutil.which(program) is not None


# ---------- программа и запуск ----------

def _exe(name: str) -> str:
    return name + (".exe" if IS_WINDOWS else "")


def install_dir() -> Path:
    """Каталог установки программы (рядом с исполняемым файлом/скриптами).

    Под PyInstaller (`sys.frozen`) `__file__` указывает во временный каталог
    `_MEIxxxx`, поэтому берём `sys.executable`. Иначе — каталог этого модуля:
    в Linux это `~/.local/bin` после установки, в исходниках — `python/installer/bin`.
    """
    if getattr(sys, "frozen", False):
        return Path(sys.executable).resolve().parent
    return Path(__file__).resolve().parent


def script_path(name: str) -> Path:
    """Путь к установленному скрипту/исполняемому файлу программы.

    `.exe` добавляется только под PyInstaller на Windows (там компоненты —
    отдельные exe). В исходниках/при установке скриптами файлы без расширения.
    """
    if IS_WINDOWS and getattr(sys, "frozen", False):
        return install_dir() / (name + ".exe")
    return install_dir() / name


def script_command(name: str, *args) -> list:
    """Командная строка для запуска компонента программы.

    Под PyInstaller перезапускается сам exe с аргументами; иначе — скрипт
    через текущий интерпретатор (`sys.executable`).
    """
    target = script_path(name)
    if getattr(sys, "frozen", False):
        return [str(target), *args]
    return [sys.executable, str(target), *args]


def run_script(name: str, *args, **kwargs):
    """Синхронный запуск компонента программы (скрипт или exe)."""
    return subprocess.run(script_command(name, *args), **kwargs)


def popen_script(name: str, *args, **kwargs):
    """Асинхронный запуск компонента программы (скрипт или exe)."""
    return subprocess.Popen(script_command(name, *args), **kwargs)


def find_rclone() -> str:
    """Ищет rclone: установленный программой, затем PATH, затем стандартные пути."""
    candidates = [install_dir() / _exe("rclone")]
    found = shutil.which("rclone")
    if found:
        candidates.append(Path(found))
    if IS_WINDOWS:
        base = os.environ.get("APPDATA") or (HOME / "AppData" / "Roaming")
        candidates.append(Path(base) / "rclone" / "rclone.exe")
    else:
        candidates += [Path("/usr/local/bin/rclone"), Path("/usr/bin/rclone")]
    for path in candidates:
        try:
            if path.exists():
                return str(path)
        except OSError:
            continue
    return "rclone"


# ---------- блокировка ----------

class FileLock:
    """Эксклюзивная блокировка файла: fcntl.flock на POSIX, msvcrt на Windows."""

    def __init__(self, path):
        self.path = Path(path)
        self._fh = None

    def acquire(self) -> bool:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        try:
            self._fh = self.path.open("a+")
        except OSError:
            return False
        try:
            if IS_WINDOWS:
                import msvcrt
                msvcrt.locking(self._fh.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(self._fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            try:
                self._fh.close()
            except OSError:
                pass
            self._fh = None
            return False
        return True

    def release(self) -> None:
        if self._fh is None:
            return
        try:
            if IS_WINDOWS:
                import msvcrt
                msvcrt.locking(self._fh.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                import fcntl
                fcntl.flock(self._fh.fileno(), fcntl.LOCK_UN)
        except OSError:
            pass
        try:
            self._fh.close()
        except OSError:
            pass
        self._fh = None

    def __enter__(self) -> "FileLock":
        if not self.acquire():
            raise OSError(f"не удалось получить блокировку {self.path}")
        return self

    def __exit__(self, *exc) -> None:
        self.release()


# ---------- сигналы ----------

def install_signal_handlers(handler) -> None:
    """Ставит обработчик на SIGINT и SIGTERM (где он есть)."""
    import signal
    signals = [signal.SIGINT]
    for name in ("SIGTERM", "SIGBREAK"):
        sig = getattr(signal, name, None)
        if sig is not None:
            signals.append(sig)
    for sig in signals:
        try:
            signal.signal(sig, handler)
        except (ValueError, OSError):
            pass


# ---------- файловая система ----------

def local_fs_type(path) -> str:
    """Тип ФС, на которой лежит путь. Windows → ntfs (там имена с ':' нельзя)."""
    if IS_WINDOWS:
        return "ntfs"
    if not IS_LINUX:
        # macOS: APFS/HFS+ допускают ':', защита имён не нужна.
        return ""
    try:
        target = Path(path).resolve()
    except OSError:
        target = Path(path)
    best_mount, best_type = "", ""
    try:
        with open("/proc/mounts", "r", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                fields = line.split()
                if len(fields) < 3:
                    continue
                mount = fields[1].replace("\\040", " ")
                try:
                    target.relative_to(Path(mount))
                except (ValueError, OSError):
                    continue
                if len(mount) >= len(best_mount):
                    best_mount, best_type = mount, fields[2]
    except OSError:
        return ""
    return best_type.lower()


# ---------- служба ----------

def _cp(args, rc: int = 0, out: str = "", err: str = "") -> subprocess.CompletedProcess:
    return subprocess.CompletedProcess(args, rc, out, err)


def _pine(pid: int) -> bool:
    if pid <= 0:
        return False
    if IS_WINDOWS:
        try:
            res = subprocess.run(["tasklist", "/FI", f"PID eq {pid}"],
                                 capture_output=True, encoding="utf-8", errors="replace", timeout=15)
            return str(pid) in (res.stdout or "")
        except (OSError, subprocess.TimeoutExpired):
            return False
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def _linux_service(args) -> subprocess.CompletedProcess | None:
    try:
        return subprocess.run(["systemctl", "--user", *args], capture_output=True,
                              encoding="utf-8", errors="replace", timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return None


def _macos_plist() -> Path:
    return HOME / "Library" / "LaunchAgents" / f"{LAUNCHD_LABEL}.plist"


def _macos_service(args) -> subprocess.CompletedProcess:
    action = args[0] if args else ""
    plist = _macos_plist()
    if action == "is-active":
        try:
            res = subprocess.run(["launchctl", "print", f"gui/{os.getuid()}/{LAUNCHD_LABEL}"],
                                 capture_output=True, encoding="utf-8", errors="replace", timeout=15)
            return _cp(args, 0 if res.returncode == 0 else 3,
                       "active\n" if res.returncode == 0 else "inactive\n")
        except (OSError, subprocess.TimeoutExpired):
            return _cp(args, 3, "inactive\n")
    if action == "is-enabled":
        return _cp(args, 0 if plist.exists() else 1,
                   "enabled\n" if plist.exists() else "disabled\n")
    cmds = {
        "start": ["launchctl", "load", "-w", str(plist)],
        "stop": ["launchctl", "unload", "-w", str(plist)],
        "restart": None,
        "enable": ["launchctl", "load", "-w", str(plist)],
        "disable": ["launchctl", "unload", "-w", str(plist)],
    }
    if action == "restart":
        try:
            subprocess.run(["launchctl", "unload", str(plist)], capture_output=True, timeout=30)
            res = subprocess.run(["launchctl", "load", "-w", str(plist)],
                                 capture_output=True, encoding="utf-8", errors="replace", timeout=30)
            return _cp(args, res.returncode, res.stdout, res.stderr)
        except (OSError, subprocess.TimeoutExpired) as exc:
            return _cp(args, 1, "", str(exc))
    cmd = cmds.get(action)
    if not cmd:
        return _cp(args, 1, "", f"неизвестное действие: {action}")
    try:
        res = subprocess.run(cmd, capture_output=True, encoding="utf-8", errors="replace", timeout=60)
        return _cp(args, res.returncode, res.stdout, res.stderr)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _cp(args, 1, "", str(exc))


def _windows_run_key():
    import winreg
    return winreg, r"Software\Microsoft\Windows\CurrentVersion\Run", "Яндекс.Диск"


def _windows_service(args) -> subprocess.CompletedProcess:
    action = args[0] if args else ""
    state = state_dir()
    state.mkdir(parents=True, exist_ok=True)
    pid_path = state / "yandex-rclone-sync.pid"
    if action == "is-active":
        try:
            pid = int(pid_path.read_text(encoding="utf-8").strip() or 0)
        except (OSError, ValueError):
            pid = 0
        return _cp(args, 0 if _pine(pid) else 3,
                   "active\n" if _pine(pid) else "inactive\n")
    if action == "is-enabled":
        try:
            winreg, key, name = _windows_run_key()
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as h:
                winreg.QueryValueEx(h, name)
            return _cp(args, 0, "enabled\n")
        except OSError:
            return _cp(args, 1, "disabled\n")
    if action in ("start", "restart"):
        try:
            if action == "restart":
                _windows_service(("stop",))
            flags = 0
            if hasattr(subprocess, "DETACHED_PROCESS"):
                flags = subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP
            proc = popen_script("yandex-rclone-sync", creationflags=flags,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            pid_path.write_text(str(proc.pid), encoding="utf-8")
            return _cp(args, 0)
        except OSError as exc:
            return _cp(args, 1, "", str(exc))
    if action == "stop":
        try:
            pid = int(pid_path.read_text(encoding="utf-8").strip() or 0)
        except (OSError, ValueError):
            pid = 0
        try:
            if pid:
                subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"],
                               capture_output=True, timeout=30)
            pid_path.unlink(missing_ok=True)
            return _cp(args, 0)
        except (OSError, subprocess.TimeoutExpired) as exc:
            return _cp(args, 1, "", str(exc))
    if action in ("enable", "disable"):
        try:
            winreg, key, name = _windows_run_key()
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0,
                                winreg.KEY_SET_VALUE) as h:
                if action == "enable":
                    cmd = subprocess.list2cmdline(script_command("yandex-rclone-sync"))
                    winreg.SetValueEx(h, name, 0, winreg.REG_SZ, cmd)
                else:
                    try:
                        winreg.DeleteValue(h, name)
                    except FileNotFoundError:
                        pass
            return _cp(args, 0)
        except OSError as exc:
            return _cp(args, 1, "", str(exc))
    return _cp(args, 1, "", f"неизвестное действие: {action}")


def service_control(*args) -> subprocess.CompletedProcess | None:
    """Совместимый с `systemctl --user` интерфейс для всех ОС."""
    if IS_LINUX:
        return _linux_service(args)
    if IS_MACOS:
        return _macos_service(args)
    if IS_WINDOWS:
        return _windows_service(args)
    return None


# ---------- уведомления ----------

def _ps_quote(text: str) -> str:
    return "'" + str(text).replace("'", "''") + "'"


def notify(title: str, body: str, urgency: str = "normal",
           timeout: int | None = None, icon: str = "folder-cloud") -> None:
    if IS_LINUX:
        if not have("notify-send"):
            return
        cmd = ["notify-send", "-a", APP, "-i", icon, "-u", urgency]
        if timeout:
            cmd += ["-t", str(timeout)]
        cmd += [title, body]
        try:
            subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except OSError:
            pass
        return
    if IS_MACOS:
        if not have("osascript"):
            return
        script = (f'display notification {json.dumps(str(body))} '
                  f'with title {json.dumps(str(title))}')
        try:
            subprocess.Popen(["osascript", "-e", script],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except OSError:
            pass
        return
    # Windows: BurntToast, если есть; иначе msg.
    ps = (f"if (Get-Command New-BurntToastNotification -ErrorAction SilentlyContinue) "
          f"{{ New-BurntToastNotification -Text {_ps_quote(title)}, {_ps_quote(body)} }}")
    try:
        res = subprocess.run(["powershell", "-NoProfile", "-Command", ps],
                             capture_output=True, timeout=20)
        if res.returncode == 0:
            return
    except (OSError, subprocess.TimeoutExpired):
        pass
    try:
        subprocess.Popen(["msg", "*", f"{title}: {body}"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except OSError:
        pass


# ---------- буфер обмена ----------

def copy_to_clipboard(text: str) -> bool:
    if IS_MACOS:
        commands = [["pbcopy"]]
    elif IS_WINDOWS:
        commands = [["powershell", "-NoProfile", "-Command", "$input | Set-Clipboard"]]
    else:
        commands = []
        if os.environ.get("WAYLAND_DISPLAY") and have("wl-copy"):
            commands.append(["wl-copy"])
        if have("xclip"):
            commands.append(["xclip", "-selection", "clipboard"])
        if have("xsel"):
            commands.append(["xsel", "--clipboard", "--input"])
    for cmd in commands:
        try:
            proc = subprocess.run(cmd, input=text.encode("utf-8"), timeout=15,
                                  check=False, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL)
            if proc.returncode == 0:
                return True
        except (OSError, subprocess.TimeoutExpired):
            continue
    return False


# ---------- открыть путь ----------

def open_path(target) -> bool:
    if IS_WINDOWS:
        try:
            os.startfile(str(target))  # type: ignore[attr-defined]
            return True
        except OSError:
            return False
    if IS_MACOS:
        commands = [["open", str(target)]]
    else:
        commands = [["xdg-open", str(target)], ["gio", "open", str(target)]]
    for cmd in commands:
        try:
            subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            return True
        except OSError:
            continue
    return False


# ---------- диалоги (Windows) ----------
# На Windows используются PowerShell + WinForms (входят в систему, не требуют
# дополнительных зависимостей Python). На POSIX диалоги реализованы в самих
# скриптах через kdialog/zenity/терминал.

def _ps_run(script: str, timeout: int = 600) -> str | None:
    """Выполняет PowerShell-фрагмент (STA, для WinForms) и возвращает stdout."""
    try:
        res = subprocess.run(
            ["powershell", "-NoProfile", "-Sta", "-ExecutionPolicy", "Bypass",
             "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; " + script],
            capture_output=True, encoding="utf-8", errors="replace", timeout=timeout)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if res.returncode != 0:
        return None
    return (res.stdout or "").strip()


def win_error(title: str, text: str) -> None:
    """Диалог ошибки (MessageBox)."""
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        f"[System.Windows.Forms.MessageBox]::Show({_ps_quote(text)}, {_ps_quote(title)}, "
        "[System.Windows.Forms.MessageBoxButtons]::OK, "
        "[System.Windows.Forms.MessageBoxIcon]::Error) | Out-Null")
    _ps_run(script, timeout=300)


def win_info(title: str, text: str) -> None:
    """Информационный диалог (MessageBox)."""
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        f"[System.Windows.Forms.MessageBox]::Show({_ps_quote(text)}, {_ps_quote(title)}, "
        "[System.Windows.Forms.MessageBoxButtons]::OK, "
        "[System.Windows.Forms.MessageBoxIcon]::Information) | Out-Null")
    _ps_run(script, timeout=300)


def win_confirm(title: str, text: str) -> bool:
    """Вопрос «да/нет» (MessageBox Yes/No)."""
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        f"$r = [System.Windows.Forms.MessageBox]::Show({_ps_quote(text)}, {_ps_quote(title)}, "
        "[System.Windows.Forms.MessageBoxButtons]::YesNo, "
        "[System.Windows.Forms.MessageBoxIcon]::Question); "
        "if ($r -eq [System.Windows.Forms.DialogResult]::Yes) { 'yes' }")
    return _ps_run(script, timeout=300) == "yes"


def win_input(title: str, label: str, password: bool = False) -> str | None:
    """Строка ввода (опционально маскированный пароль). None при отмене."""
    mask = "$true" if password else "$false"
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        "Add-Type -AssemblyName System.Drawing; "
        "$f = New-Object System.Windows.Forms.Form; "
        f"$f.Text = {_ps_quote(title)}; "
        "$f.Size = New-Object System.Drawing.Size(440, 170); "
        "$f.StartPosition = 'CenterScreen'; "
        "$l = New-Object System.Windows.Forms.Label; "
        f"$l.Text = {_ps_quote(label)}; "
        "$l.Location = New-Object System.Drawing.Point(12, 12); "
        "$l.Size = New-Object System.Drawing.Size(410, 42); "
        "$t = New-Object System.Windows.Forms.TextBox; "
        "$t.Location = New-Object System.Drawing.Point(12, 60); "
        "$t.Size = New-Object System.Drawing.Size(410, 20); "
        f"$t.UseSystemPasswordChar = {mask}; "
        "$b = New-Object System.Windows.Forms.Button; "
        "$b.Text = 'OK'; $b.DialogResult = 'OK'; "
        "$b.Location = New-Object System.Drawing.Point(12, 95); "
        "$c = New-Object System.Windows.Forms.Button; "
        "$c.Text = 'Отмена'; $c.DialogResult = 'Cancel'; "
        "$c.Location = New-Object System.Drawing.Point(100, 95); "
        "$f.Controls.Add($l); $f.Controls.Add($t); $f.Controls.Add($b); $f.Controls.Add($c); "
        "$f.AcceptButton = $b; $f.CancelButton = $c; "
        "if ($f.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $t.Text }")
    out = _ps_run(script, timeout=900)
    return out if out else None


def win_folder_dialog(title: str, start: str = "") -> str | None:
    """Выбор существующей папки. None при отмене."""
    selected = _ps_quote(start) if start else "''"
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        "$d = New-Object System.Windows.Forms.FolderBrowserDialog; "
        f"$d.Description = {_ps_quote(title)}; "
        f"if ({selected} -ne '') {{ $d.SelectedPath = {selected} }}; "
        "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $d.SelectedPath }")
    out = _ps_run(script, timeout=900)
    return out if out else None


def win_file_dialog(title: str, start: str = "") -> str | None:
    """Выбор файла. None при отмене."""
    initial = _ps_quote(start) if start else "''"
    script = (
        "Add-Type -AssemblyName System.Windows.Forms; "
        "$d = New-Object System.Windows.Forms.OpenFileDialog; "
        f"$d.Title = {_ps_quote(title)}; "
        f"if ({initial} -ne '') {{ $d.InitialDirectory = {initial} }}; "
        "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $d.FileName }")
    out = _ps_run(script, timeout=900)
    return out if out else None


# ---------- диалоги (macOS) ----------
# setup-oauth / setup-webdav вызывают ask_text(...) на macOS. Раньше функции
# не было, и мастер падал с AttributeError. Реализовано через osascript:

_MACOS_ASK_SCRIPT = (
    "on run argv\n"
    "  set theTitle to item 1 of argv\n"
    "  set thePrompt to item 2 of argv\n"
    "  set hiddenAnswer to (item 3 of argv is \"1\")\n"
    "  if hiddenAnswer then\n"
    "    set dlg to display dialog thePrompt with title theTitle default answer \"\" "
    "buttons {\"Отмена\", \"OK\"} default button \"OK\" with hidden answer\n"
    "  else\n"
    "    set dlg to display dialog thePrompt with title theTitle default answer \"\" "
    "buttons {\"Отмена\", \"OK\"} default button \"OK\"\n"
    "  end if\n"
    "  return text returned of dlg\n"
    "end run"
)


def ask_text(title: str, label: str, hidden: bool = False) -> str | None:
    """Строка ввода через osascript. None при отмене или вне macOS."""
    if not IS_MACOS or not have("osascript"):
        return None
    try:
        res = subprocess.run(
            ["osascript", "-e", _MACOS_ASK_SCRIPT, "--",
             str(title), str(label), "1" if hidden else "0"],
            capture_output=True, encoding="utf-8", errors="replace", timeout=900)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if res.returncode != 0:
        return None
    out = (res.stdout or "").rstrip("\r\n")
    return out if out else None


def ask_password(title: str, label: str) -> str | None:
    """То же, но с маскированным вводом."""
    return ask_text(title, label, hidden=True)


# ---------- контекстное меню проводника ----------

def windows_context_menu(enabled: bool) -> tuple[bool, str]:
    """Ставит/убирает пункт «Яндекс.Диск» в контекстном меню проводника.

    Используются per-user ключи (без прав администратора):
      HKCU\\Software\\Classes\\*\\shell\\Яндекс.Диск\\command
      HKCU\\Software\\Classes\\Directory\\shell\\Яндекс.Диск\\command
    """
    import winreg
    cmd = subprocess.list2cmdline(script_command("yandex-rclone-menu", "--copy", "%1"))
    roots = [r"Software\Classes\*\shell\Яндекс.Диск",
             r"Software\Classes\Directory\shell\Яндекс.Диск"]
    try:
        for root in roots:
            if enabled:
                key = winreg.CreateKey(winreg.HKEY_CURRENT_USER, root + r"\command")
                winreg.SetValueEx(key, None, 0, winreg.REG_SZ, cmd)
                winreg.CloseKey(key)
            else:
                winreg.DeleteKey(winreg.HKEY_CURRENT_USER, root + r"\command")
                winreg.DeleteKey(winreg.HKEY_CURRENT_USER, root)
    except FileNotFoundError:
        return True, ""
    except OSError as exc:
        return False, str(exc)
    return True, ""


def windows_context_menu_status() -> bool:
    """Включён ли пункт «Яндекс.Диск» в контекстном меню проводника."""
    import winreg
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,
                            r"Software\Classes\*\shell\Яндекс.Диск\command") as _h:
            return True
    except OSError:
        return False
