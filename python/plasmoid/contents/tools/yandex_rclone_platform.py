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


def have(program: str) -> bool:
    return shutil.which(program) is not None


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


def _sync_script() -> Path:
    return Path(__file__).resolve().with_name("yandex-rclone-sync")


def _pine(pid: int) -> bool:
    if pid <= 0:
        return False
    if IS_WINDOWS:
        try:
            res = subprocess.run(["tasklist", "/FI", f"PID eq {pid}"],
                                 capture_output=True, text=True, timeout=15)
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
                              text=True, timeout=60)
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
                                 capture_output=True, text=True, timeout=15)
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
                                 capture_output=True, text=True, timeout=30)
            return _cp(args, res.returncode, res.stdout, res.stderr)
        except (OSError, subprocess.TimeoutExpired) as exc:
            return _cp(args, 1, "", str(exc))
    cmd = cmds.get(action)
    if not cmd:
        return _cp(args, 1, "", f"неизвестное действие: {action}")
    try:
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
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
            proc = subprocess.Popen([sys.executable, str(_sync_script())],
                                    creationflags=flags,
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
                    cmd = f'"{sys.executable}" "{_sync_script()}"'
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
