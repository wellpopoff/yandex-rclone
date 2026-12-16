#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""engine.py — macOS-движок установщика клиента Яндекс.Диска через rclone.

Тот же протокол, что и `engine.sh` для Linux: вызывается Qt-мастером
(`ui/engine_client.py`) с `--stage STAGE --json --payload DIR --prefix DIR`
и печатает JSON-события (`step`, `log`, `error`, `done`, `folders`,
`oauth-wait`). Этап `check` печатает один JSON-объект с результатом.

Отличия macOS:
  * каталоги — `~/Library/Application Support/yandex-rclone/...`;
  * служба — LaunchAgent (`launchctl`), а не systemd;
  * интеграция — Finder Quick Action (`~/Library/Services`), а не Dolphin;
  * пакеты не ставятся через apt/pkexec — rclone скачивается с rclone.org.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
import uuid
import zipfile
from pathlib import Path

# Платформенный слой лежит рядом, в bin/.
sys.path.insert(0, str(Path(__file__).resolve().parent / "bin"))
import yandex_rclone_platform as platform  # noqa: E402

APP = "Яндекс.Диск (rclone)"
REMOTE = "yandex"
APP_VERSION = "2.0.12"

HOME = platform.HOME
BIN_DIR = platform.bindir()
SHARE_DIR = platform.share_dir()
ICON_DIR = SHARE_DIR / "icons"
BACKUP_DIR = SHARE_DIR / "backup"
CONFIG_DIR = platform.config_dir()
CONFIG_JSON = CONFIG_DIR / "config.json"
STATE_DIR = platform.state_dir()
INSTALLED_JSON = SHARE_DIR / "installed.json"
RCLONE_CONF = platform.rclone_config()
RCLONE_BIN = BIN_DIR / "rclone"
LAUNCH_AGENTS = HOME / "Library" / "LaunchAgents"
UNIT_FILE = LAUNCH_AGENTS / "com.yandex.rclone.plist"
TRAY_UNIT = LAUNCH_AGENTS / "com.yandex.rclone.tray.plist"
LAUNCHD_LABEL = "com.yandex.rclone"
TRAY_LABEL = "com.yandex.rclone.tray"
TRAY_BIN = BIN_DIR / "yandex-rclone-tray-macos"
CONTROL_BIN = BIN_DIR / "yandex-rclone-control"
SERVICES_DIR = HOME / "Library" / "Services"
FINDER_WORKFLOW = SERVICES_DIR / "Яндекс.Диск — ссылка.workflow"

JSON_MODE = False
WORKDIR = Path(__file__).resolve().parent
PREFIX = HOME
PAYLOAD_SHA = ""
LOCAL_ROOT = ""


# ---------- вывод / события ----------

def emit(event: str, **data) -> None:
    payload = {"event": event, **data}
    print(json.dumps(payload, ensure_ascii=False), flush=True)


def log(text: str) -> None:
    if JSON_MODE:
        print(text, file=sys.stderr, flush=True)
    else:
        print(text, flush=True)


def step(text: str) -> None:
    if JSON_MODE:
        print(f"\n==> {text}", file=sys.stderr, flush=True)
        emit("step", text=text)
    else:
        print(f"\n==> {text}", flush=True)


def ok(text: str) -> None:
    if JSON_MODE:
        emit("log", text="✓ " + text)
    else:
        print("✓ " + text, flush=True)


def warn(text: str) -> None:
    print(f"! {text}", file=sys.stderr, flush=True)


def die(text: str) -> None:
    if JSON_MODE:
        emit("error", text=text)
    else:
        print("✗ " + text, file=sys.stderr, flush=True)
    raise SystemExit(1)


def have(program: str) -> bool:
    return shutil.which(program) is not None


def _python_with(module: str) -> str:
    """Ищет интерпретатор, в котором импортируется module (rumps/PyQt6)."""
    venv_py = HOME / "Library" / "Application Support" / "yandex-rclone" / "venv" / "bin" / "python3"
    candidates = [str(venv_py), sys.executable, shutil.which("python3"),
                  "/opt/homebrew/bin/python3", "/usr/local/bin/python3",
                  "/usr/bin/python3"]
    seen = set()
    for py in candidates:
        if not py or py in seen:
            continue
        seen.add(py)
        if not Path(py).exists():
            continue
        res = run([py, "-c", f"import {module}"], timeout=20)
        if res.returncode == 0:
            return py
    return sys.executable or "/usr/bin/python3"


def run(cmd, timeout=120, **kwargs):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, **kwargs)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return subprocess.CompletedProcess(cmd, 1, "", str(exc))


# ---------- rclone ----------

def rclone_exec() -> str:
    if RCLONE_BIN.exists():
        return str(RCLONE_BIN)
    found = platform.find_rclone()
    return found


def cloud_ready() -> bool:
    binary = rclone_exec()
    if not binary:
        return False
    res = run([binary, "--config", str(RCLONE_CONF), "lsf", f"{REMOTE}:",
               "--dirs-only", "--max-depth", "1"], timeout=90)
    return res.returncode == 0


def _rclone_zip_url() -> str:
    machine = os.uname().machine if hasattr(os, "uname") else "x86_64"
    arch = "arm64" if machine in ("arm64", "aarch64") else "amd64"
    return f"https://downloads.rclone.org/rclone-current-osx-{arch}.zip"


def install_rclone() -> None:
    if cloud_ready() or rclone_exec() != "rclone":
        return
    if RCLONE_BIN.exists():
        return
    step("Загрузка rclone с rclone.org")
    BIN_DIR.mkdir(parents=True, exist_ok=True)
    url = _rclone_zip_url()
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp) / "rclone.zip"
        try:
            with urllib.request.urlopen(url, timeout=180) as resp, open(archive, "wb") as fh:
                shutil.copyfileobj(resp, fh)
        except Exception as exc:  # noqa: BLE001
            die(f"не удалось скачать rclone: {exc}")
        try:
            with zipfile.ZipFile(archive) as zf:
                member = next((n for n in zf.namelist()
                               if n.endswith("/rclone") or n == "rclone"), None)
                if not member:
                    die("в архиве rclone нет исполняемого файла")
                with zf.open(member) as src, open(RCLONE_BIN, "wb") as dst:
                    shutil.copyfileobj(src, dst)
        except (zipfile.BadZipFile, OSError) as exc:
            die(f"не удалось распаковать rclone: {exc}")
    RCLONE_BIN.chmod(0o755)
    ok(f"rclone установлен: {RCLONE_BIN}")


def install_python_deps() -> None:
    """Доставляет rumps (для menu bar-трея) в текущее окружение.

    PyQt6 для самого мастера уже установлен bootstrap-приложением, поэтому
    здесь достаточно rumps. Ставим через pip того интерпретатора, под которым
    работает мастер (обычно это venv установщика).
    """
    py = sys.executable or "python3"
    if run([py, "-c", "import rumps"], timeout=20).returncode == 0:
        return
    step("Установка rumps (индикатор в строке меню)")
    res = run([py, "-m", "pip", "install", "--upgrade", "rumps"], timeout=900)
    if res.returncode == 0:
        ok("rumps установлен")
    else:
        warn("не удалось установить rumps: "
             + ((res.stderr or res.stdout or "").strip()[-200:] or "нет вывода"))


# ---------- доступ к облаку ----------

def oauth_setup(client_id: str, client_secret: str, builtin: bool) -> bool:
    binary = rclone_exec()
    if not binary:
        die("rclone не найден")
    RCLONE_CONF.parent.mkdir(parents=True, exist_ok=True)
    cmd = [binary, "--config", str(RCLONE_CONF), "authorize", REMOTE]
    if not builtin:
        cmd += [client_id, client_secret]
    step("Авторизация Яндекс.Диска")
    emit("oauth-wait", text="Откройте браузер и разрешите доступ")
    res = run(cmd, timeout=900)
    out = (res.stdout or "") + "\n" + (res.stderr or "")
    token = ""
    for line in out.splitlines():
        line = line.strip()
        start = line.find("{")
        if start < 0:
            continue
        try:
            data = json.loads(line[start:])
        except ValueError:
            continue
        if isinstance(data, dict) and data.get("access_token"):
            token = line[start:]
            break
    if not token:
        warn("не удалось получить токен")
        return False
    args = [binary, "--config", str(RCLONE_CONF), "config", "create", REMOTE, "yandex"]
    if not builtin:
        args += [f"client_id={client_id}", f"client_secret={client_secret}"]
    args += [f"token={token}", "--non-interactive"]
    res = run(args, timeout=120)
    if res.returncode != 0:
        warn((res.stderr or res.stdout or "").strip()[-300:])
        return False
    try:
        RCLONE_CONF.chmod(0o600)
    except OSError:
        pass
    return cloud_ready()


def webdav_setup(login: str, password: str) -> bool:
    binary = rclone_exec()
    if not binary:
        die("rclone не найден")
    if not login or not password:
        die("не переданы логин и пароль приложения")
    obscured = run([binary, "obscure", password], timeout=60).stdout.strip()
    if not obscured:
        die("не удалось зашифровать пароль")
    RCLONE_CONF.parent.mkdir(parents=True, exist_ok=True)
    res = run([binary, "--config", str(RCLONE_CONF), "config", "create", REMOTE, "webdav",
               "url=https://webdav.yandex.ru", "vendor=other",
               f"user={login}", f"pass={obscured}", "--non-interactive"], timeout=90)
    if res.returncode != 0:
        die("не удалось сохранить настройки WebDAV")
    try:
        RCLONE_CONF.chmod(0o600)
    except OSError:
        pass
    return cloud_ready()


# ---------- шаблоны и LaunchAgent ----------

def _template(name: str) -> str | None:
    path = WORKDIR / "templates" / name
    try:
        return path.read_text(encoding="utf-8")
    except OSError:
        return None


def _render(text: str, subs: dict) -> str:
    for key, value in subs.items():
        text = text.replace("@" + key + "@", str(value))
    return text


def _plist_sync(python: str) -> str:
    template = _template("com.yandex.rclone.plist.in")
    subs = {
        "PYTHON": python,
        "PREFIX": HOME,
        "BIN_DIR": BIN_DIR,
        "STATE_DIR": STATE_DIR,
        "HOME": HOME,
        "LABEL": LAUNCHD_LABEL,
        "LOG": STATE_DIR / "logs" / "sync.log",
    }
    if template:
        return _render(template, subs)
    body = {
        "Label": LAUNCHD_LABEL,
        "ProgramArguments": [python, str(BIN_DIR / "yandex-rclone-sync")],
        "RunAtLoad": True,
        "KeepAlive": True,
        "ProcessType": "Background",
        "StandardOutPath": str(STATE_DIR / "logs" / "sync.log"),
        "StandardErrorPath": str(STATE_DIR / "logs" / "sync.log"),
        "EnvironmentVariables": {
            "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        },
    }
    return _plist_dict(body)


def _plist_tray(python: str) -> str:
    template = _template("com.yandex.rclone.tray.plist.in")
    subs = {
        "PYTHON": python,
        "PREFIX": HOME,
        "BIN_DIR": BIN_DIR,
        "STATE_DIR": STATE_DIR,
        "HOME": HOME,
        "LABEL": TRAY_LABEL,
        "LOG": STATE_DIR / "logs" / "tray.log",
    }
    if template:
        return _render(template, subs)
    body = {
        "Label": TRAY_LABEL,
        "ProgramArguments": [python, str(TRAY_BIN)],
        "RunAtLoad": True,
        "KeepAlive": True,
        "ProcessType": "Interactive",
        "StandardOutPath": str(STATE_DIR / "logs" / "tray.log"),
        "StandardErrorPath": str(STATE_DIR / "logs" / "tray.log"),
        "EnvironmentVariables": {
            "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        },
    }
    return _plist_dict(body)


def _plist_dict(data: dict) -> str:
    def value(v) -> str:
        if isinstance(v, bool):
            return "<true/>" if v else "<false/>"
        if isinstance(v, (int, float)):
            return f"<integer>{v}</integer>"
        if isinstance(v, list):
            return "<array>" + "".join(value(x) for x in v) + "</array>"
        if isinstance(v, dict):
            return "<dict>" + "".join(f"<key>{k}</key>{value(x)}"
                                      for k, x in v.items()) + "</dict>"
        return f"<string>{_xml_escape(str(v))}</string>"

    return ("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
            "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" "
            "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n"
            "<plist version=\"1.0\">\n" + value(data) + "\n</plist>\n")


def _xml_escape(text: str) -> str:
    return (text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;"))


def _launchctl(*args, timeout=60):
    return run(["launchctl", *args], timeout=timeout)


# ---------- Finder Quick Action ----------

def _finder_workflow_document(command: str) -> str:
    """Минимальный Automator-воркфлоу: «Run Shell Script» для файлов Finder."""
    def uid() -> str:
        return str(uuid.uuid4()).upper()

    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AMApplicationBuild</key><string>521</string>
  <key>AMApplicationVersion</key><string>2.10</string>
  <key>AMDocumentVersion</key><string>2</string>
  <key>actions</key>
  <array>
    <dict>
      <key>action</key>
      <dict>
        <key>AMAccepts</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Optional</key><true/>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>AMActionVersion</key><string>2.0.3</string>
        <key>AMApplication</key><array><string>Automator</string></array>
        <key>AMParameterProperties</key>
        <dict>
          <key>COMMAND_STRING</key><dict/>
          <key>CheckedForUserDefaultShell</key><dict/>
          <key>inputMethod</key><dict/>
          <key>shell</key><dict/>
          <key>source</key><dict/>
        </dict>
        <key>AMProvides</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>ActionBundlePath</key><string>/System/Library/Automator/Run Shell Script.action</string>
        <key>ActionName</key><string>Run Shell Script</string>
        <key>ActionParameters</key>
        <dict>
          <key>COMMAND_STRING</key><string>{_xml_escape(command)}</string>
          <key>CheckedForUserDefaultShell</key><true/>
          <key>inputMethod</key><integer>1</integer>
          <key>shell</key><string>/bin/sh</string>
          <key>source</key><string></string>
        </dict>
        <key>BundleIdentifier</key><string>com.apple.RunShellScript</string>
        <key>CFBundleVersion</key><string>2.0.3</string>
        <key>CanShowSelectedItemsWhenRun</key><false/>
        <key>CanShowWhenRun</key><true/>
        <key>Category</key><array><string>AMCategoryUtilities</string></array>
        <key>Class Name</key><string>RunShellScriptAction</string>
        <key>InputUUID</key><string>{uid()}</string>
        <key>OutputUUID</key><string>{uid()}</string>
        <key>UUID</key><string>{uid()}</string>
        <key>UnlocalizedApplications</key><array><string>Automator</string></array>
        <key>arguments</key><dict/>
        <key>isViewVisible</key><integer>1</integer>
        <key>location</key><string>309.000000:253.000000</string>
        <key>nibPath</key><string>/System/Library/Automator/Run Shell Script.action/Contents/Resources/Base.lproj/main.nib</string>
      </dict>
      <key>isViewVisible</key><integer>1</integer>
    </dict>
  </array>
  <key>connectors</key><dict/>
  <key>workflowMetaData</key>
  <dict>
    <key>applicationBundleIDsByPath</key><dict/>
    <key>applicationPaths</key><array/>
    <key>inputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>outputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>presentationMode</key><integer>15</integer>
    <key>processesInput</key><integer>0</integer>
    <key>serviceApplicationBundleID</key><string>com.apple.finder</string>
    <key>serviceApplicationPath</key><string>/System/Library/CoreServices/Finder.app</string>
    <key>serviceInputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>serviceOutputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>serviceProcessesInput</key><integer>0</integer>
    <key>systemImageName</key><string>NSActionTemplate</string>
    <key>useAutomaticInputType</key><integer>0</integer>
    <key>workflowTypeIdentifier</key><string>com.apple.Automator.servicesMenu</string>
  </dict>
</dict>
</plist>
"""


def _finder_workflow_info() -> str:
    return """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.yandex.rclone.link</string>
  <key>CFBundleName</key><string>Яндекс.Диск — ссылка</string>
  <key>CFBundleVersion</key><string>1.0</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
</dict>
</plist>
"""


def install_finder_action() -> bool:
    """Ставит Finder Quick Action, вызывающий yandex-rclone-menu --copy."""
    menu = BIN_DIR / "yandex-rclone-menu"
    if not menu.exists():
        return False
    python = sys.executable or "/usr/bin/python3"
    command = (f'exec "{python}" "{menu}" --copy "$@"')
    try:
        if FINDER_WORKFLOW.exists():
            shutil.rmtree(FINDER_WORKFLOW, ignore_errors=True)
        (FINDER_WORKFLOW / "Contents").mkdir(parents=True, exist_ok=True)
        (FINDER_WORKFLOW / "Contents" / "Info.plist").write_text(
            _finder_workflow_info(), encoding="utf-8")
        (FINDER_WORKFLOW / "Contents" / "document.wflow").write_text(
            _finder_workflow_document(command), encoding="utf-8")
        # Копия для повторного включения через `control link-menu on`.
        store_dir = SHARE_DIR / "integrations"
        store_dir.mkdir(parents=True, exist_ok=True)
        store = store_dir / FINDER_WORKFLOW.name
        if store.exists():
            shutil.rmtree(store, ignore_errors=True)
        shutil.copytree(FINDER_WORKFLOW, store)
        pbs = Path("/System/Library/CoreServices/pbs")
        if pbs.exists():
            run([str(pbs), "-update"], timeout=30)
        return True
    except OSError as exc:
        warn(f"не удалось установить Finder Quick Action: {exc}")
        return False


def remove_finder_action() -> None:
    if FINDER_WORKFLOW.exists():
        shutil.rmtree(FINDER_WORKFLOW, ignore_errors=True)
    pbs = Path("/System/Library/CoreServices/pbs")
    if pbs.exists():
        run([str(pbs), "-update"], timeout=30)


# ---------- конфиг ----------

def write_config(local_root: str, mount_guard: str, interval_sec: int,
                 folders: list[str], resolve: str, loser: str) -> dict:
    step("Запись настроек")
    CONFIG_DIR.mkdir(parents=True, exist_ok=True)
    if CONFIG_JSON.exists():
        stamp = time.strftime("%Y%m%d-%H%M%S")
        try:
            shutil.copy2(CONFIG_JSON, CONFIG_JSON.with_name(CONFIG_JSON.name + f".bak-{stamp}"))
        except OSError:
            pass
    normalized = _normalize_folders(folders)
    defaults = {
        "remote": REMOTE,
        "remoteRoot": "",
        "localRoot": local_root,
        "requireMount": mount_guard,
        "folders": normalized,
        "intervalSeconds": int(interval_sec),
        "bwlimit": "",
        "conflictResolve": resolve,
        "conflictLoser": loser,
        "conflictSuffix": "conflict",
        "maxDelete": 50,
        "maxDeleteSize": "1G",
        "maxLock": "2m",
        "transfers": 6,
        "checkers": 16,
        "tpslimit": 8,
        "modifyWindow": "2s",
        "trackRenames": True,
        "createEmptyDirs": True,
        "deleteEmptyFolders": False,
        "skipAfterFailures": 3,
        "excludes": [
            "~$*", ".~lock.*", "*.tmp", ".goutputstream-*", ".DS_Store", "desktop.ini",
            "**/node_modules/**", "**/.deps/**", "**/.deps-macos/**", "**/__pycache__/**",
            "**/*.pyc", "**/.venv/**", "**/venv/**", "**/dist/**", "**/build/**",
            "**/_toolchain/**", "**/.pnpm-store/**",
        ],
        "notify": {"done": True, "errors": True, "conflicts": True},
    }
    cfg = dict(defaults)
    if CONFIG_JSON.exists():
        try:
            old = json.loads(CONFIG_JSON.read_text(encoding="utf-8"))
            if isinstance(old, dict):
                cfg.update(old)
        except (OSError, ValueError):
            pass
    cfg.update({
        "localRoot": local_root,
        "requireMount": mount_guard,
        "folders": normalized,
        "intervalSeconds": int(interval_sec),
        "conflictResolve": resolve,
        "conflictLoser": loser,
    })
    CONFIG_JSON.write_text(json.dumps(cfg, ensure_ascii=False, indent=2) + "\n",
                           encoding="utf-8")
    try:
        CONFIG_JSON.chmod(0o600)
    except OSError:
        pass
    ok(f"настройки записаны: {CONFIG_JSON}")
    return cfg


def _normalize_folders(folders) -> list[str]:
    items = [str(f).strip().strip("/") for f in folders if str(f).strip()]
    result: list[str] = []
    for item in sorted(set(items), key=lambda value: (value.count("/"), value)):
        if not any(item == parent or item.startswith(parent + "/") for parent in result):
            result.append(item)
    return result


# ---------- установка файлов ----------

def stop_running() -> None:
    _launchctl("unload", "-w", str(UNIT_FILE))
    _launchctl("unload", "-w", str(TRAY_UNIT))
    _launchctl("kill", "SIGTERM", f"gui/{os.getuid()}/{LAUNCHD_LABEL}")
    _launchctl("kill", "SIGTERM", f"gui/{os.getuid()}/{TRAY_LABEL}")
    for _ in range(20):
        res = run(["pgrep", "-f", "yandex-rclone-sync"], timeout=10)
        if res.returncode != 0:
            break
        time.sleep(1)


def install_files() -> str:
    step(f"Установка файлов в {BIN_DIR}")
    stop_running()
    for directory in (BIN_DIR, ICON_DIR, CONFIG_DIR, BACKUP_DIR,
                      STATE_DIR, SERVICES_DIR, LAUNCH_AGENTS):
        directory.mkdir(parents=True, exist_ok=True)

    stamp = time.strftime("%Y%m%d-%H%M%S")
    backup = BACKUP_DIR / f"install-{stamp}"
    backup.mkdir(parents=True, exist_ok=True)

    scripts = [
        "yandex-rclone-sync", "yandex-rclone-control", "yandex-rclone-link",
        "yandex-rclone-menu", "yandex-rclone-setup-oauth",
        "yandex-rclone-setup-webdav", "yandex-rclone-tray-macos",
        "yandex_rclone_platform.py",
    ]
    for name in scripts:
        target = BIN_DIR / name
        if target.exists():
            try:
                shutil.copy2(target, backup / name)
            except OSError:
                pass
        src = WORKDIR / "bin" / name
        if src.exists():
            shutil.copy2(src, target)
            target.chmod(0o755 if not name.endswith(".py") else 0o644)
        else:
            warn(f"в payload нет {name}")

    # Иконки (SVG и PNG, если собраны).
    icons_src = WORKDIR / "share" / "icons"
    if icons_src.is_dir():
        for icon in icons_src.iterdir():
            if icon.suffix.lower() in (".svg", ".png", ".icns"):
                shutil.copy2(icon, ICON_DIR / icon.name)

    # Qt-интерфейс (настройки) и README.
    ui_src = WORKDIR / "ui"
    if ui_src.is_dir():
        ui_dst = SHARE_DIR / "ui"
        shutil.copytree(ui_src, ui_dst, dirs_exist_ok=True)
    readme = WORKDIR / "doc" / "README.md"
    if readme.exists():
        shutil.copy2(readme, CONFIG_DIR / "README.md")

    python = sys.executable or "/usr/bin/python3"
    version = APP_VERSION
    try:
        version = (WORKDIR / "VERSION").read_text(encoding="utf-8").strip() or version
    except OSError:
        pass

    # LaunchAgent демона (stdlib) и трея (нужен rumps).
    tray_python = _python_with("rumps")
    UNIT_FILE.write_text(_plist_sync(python), encoding="utf-8")
    TRAY_UNIT.write_text(_plist_tray(tray_python), encoding="utf-8")
    try:
        UNIT_FILE.chmod(0o644)
        TRAY_UNIT.chmod(0o644)
    except OSError:
        pass

    # Лаунчер настроек: открывает Qt-страницу «Параметры».
    settings = BIN_DIR / "yandex-rclone-settings"
    settings.write_text(_settings_launcher(_python_with("PyQt6")), encoding="utf-8")
    settings.chmod(0o755)

    installed = {
        "version": version,
        "installedAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "payloadSha256": PAYLOAD_SHA,
        "prefix": str(HOME),
        "app": "yandex-rclone",
    }
    INSTALLED_JSON.write_text(json.dumps(installed, ensure_ascii=False, indent=2) + "\n",
                              encoding="utf-8")
    (SHARE_DIR / "version").write_text(version + "\n", encoding="utf-8")
    ok(f"файлы установлены (резервная копия: {backup})")
    return version


def _settings_launcher(python: str) -> str:
    return f"""#!/bin/sh
exec "{python}" "{SHARE_DIR / 'ui' / 'main.py'}" \\
  --options --payload "{SHARE_DIR}" --prefix "{HOME}" "$@"
"""


# ---------- служба ----------

def enable_services(autostart: str = "on", want_tray: bool = True,
                    want_finder: bool = True) -> bool:
    step("Включение службы и автозапуска")
    autostart_on = (autostart or "on") != "off"
    # Демон
    _launchctl("unload", "-w", str(UNIT_FILE))
    if autostart_on:
        res = _launchctl("load", "-w", str(UNIT_FILE))
        if res.returncode == 0:
            ok("служба синхронизации запущена (LaunchAgent)")
        else:
            warn((res.stderr or res.stdout or "").strip()[-300:]
                 or "не удалось запустить службу")
    else:
        _launchctl("unload", "-w", str(UNIT_FILE))
        log("автозапуск синхронизации отключён (запуск вручную)")

    # Трей (menu bar)
    _launchctl("unload", "-w", str(TRAY_UNIT))
    if want_tray:
        res = _launchctl("load", "-w", str(TRAY_UNIT))
        if res.returncode == 0:
            ok("индикатор в строке меню запущен")
        else:
            warn("индикатор не запустился — запустите yandex-rclone-tray-macos вручную")
    else:
        log("индикатор в строке меню не включён")

    # Finder Quick Action (публичные ссылки)
    if want_finder:
        if install_finder_action():
            ok("Finder Quick Action «Яндекс.Диск — ссылка» установлен")
        else:
            warn("Finder Quick Action не установлен — можно создать в Automator")
    return autostart_on


# ---------- удаление ----------

def do_uninstall(purge: bool = False, last_local_root: str = "") -> None:
    step("Удаление программы")
    stop_running()
    for path in (UNIT_FILE, TRAY_UNIT):
        try:
            path.unlink()
        except OSError:
            pass
    remove_finder_action()

    names = [
        "yandex-rclone-sync", "yandex-rclone-tray", "yandex-rclone-tray-macos",
        "yandex-rclone-setup-oauth", "yandex-rclone-setup-webdav",
        "yandex-rclone-link", "yandex-rclone-menu", "yandex-rclone-control",
        "yandex-rclone-settings", "yandex_rclone_platform.py",
    ]
    for name in names:
        try:
            (BIN_DIR / name).unlink()
        except OSError:
            pass
    for path in (INSTALLED_JSON, SHARE_DIR / "version"):
        try:
            path.unlink()
        except OSError:
            pass
    shutil.rmtree(SHARE_DIR / "ui", ignore_errors=True)
    shutil.rmtree(ICON_DIR, ignore_errors=True)

    if purge:
        shutil.rmtree(CONFIG_DIR, ignore_errors=True)
        shutil.rmtree(STATE_DIR, ignore_errors=True)
        if last_local_root and Path(last_local_root).is_dir():
            shutil.rmtree(last_local_root, ignore_errors=True)
        ok("настройки, история и локальные копии удалены")
    else:
        log(f"настройки и данные сохранены: {CONFIG_DIR}, {STATE_DIR}")
    ok("программа удалена (rclone не удалялся)")


# ---------- этапы ----------

def stage_check() -> int:
    items: list[dict] = []

    def item(ident, title, ok_, detail="", required=True, hint=""):
        items.append({"id": ident, "title": title, "ok": bool(ok_),
                      "detail": detail, "required": required, "hint": hint})

    pyqt = ""
    for mod in ("PyQt6", "PyQt5"):
        try:
            __import__(mod)
            pyqt = mod
            break
        except Exception:  # noqa: BLE001
            pass
    item("qt", "Qt-интерфейс (PyQt6)", pyqt, pyqt or "не найден", hint="pip install pyqt6")

    binary = RCLONE_BIN if RCLONE_BIN.exists() else platform.find_rclone()
    rver = run([binary, "version"], timeout=20).stdout.splitlines() if binary else []
    item("rclone", "rclone", bool(binary) and binary != "rclone",
         (rver[0] if rver else "") or "не найден",
         hint="скачивается автоматически с rclone.org")

    for ident, title, program, required, hint in [
        ("curl", "curl или wget", "curl", True, "curl"),
        ("tar", "tar", "tar", True, "tar"),
        ("launchd", "launchctl (запуск службы)", "launchctl", True, "macOS"),
        ("osascript", "osascript (диалоги/уведомления)", "osascript", False, "macOS"),
        ("pgrep", "pgrep", "pgrep", False, "macOS"),
    ]:
        found = shutil.which(program)
        if ident == "curl":
            found = shutil.which("curl") or shutil.which("wget")
            program = "curl" if shutil.which("curl") else "wget"
        item(ident, title, bool(found), program if found else "не найден", required, hint)

    try:
        import zipfile  # noqa: F401
        zip_ok, zip_detail = True, "python zipfile"
    except Exception:  # noqa: BLE001
        zip_ok, zip_detail = bool(shutil.which("unzip")), "unzip" if shutil.which("unzip") else "не найден"
    item("unzip", "unzip (или python zipfile)", zip_ok, zip_detail, False, "unzip")

    pip_ok = run([sys.executable or "python3", "-m", "pip", "--version"],
                 timeout=20).returncode == 0
    item("pip", "pip (установка компонентов)", pip_ok,
         "OK" if pip_ok else "не найден", False, "python3 -m ensurepip")
    rumps_ok = run([sys.executable or "python3", "-c", "import rumps"],
                   timeout=20).returncode == 0
    item("rumps", "rumps (индикатор в строке меню)", rumps_ok,
         "OK" if rumps_ok else "не найден", True, "pip install rumps")

    if pyqt:
        item("qtsettings", "Окно настроек (Qt)", True, pyqt, False, "")
    item("finder", "Интеграция с Finder", True, "Quick Action", False, "")

    net_rclone = _net_ok("downloads.rclone.org")
    item("net-rclone", "Доступ к rclone.org", net_rclone,
         "OK" if net_rclone else "нет соединения", hint="проверьте интернет")
    net_pypi = _net_ok("pypi.org")
    item("net-pypi", "Доступ к PyPI (компоненты)", net_pypi,
         "OK" if net_pypi else "нет соединения", False,
         "нужен для установки PyQt6/rumps")
    net_yandex = _net_ok("cloud-api.yandex.net")
    item("net-yandex", "Доступ к API Яндекса", net_yandex,
         "OK" if net_yandex else "нет соединения", hint="проверьте интернет/блокировки")

    conflicts = []
    if shutil.which("pgrep"):
        if run(["pgrep", "-x", "yandex-disk"], timeout=10).returncode == 0:
            conflicts.append("запущен официальный клиент yandex-disk")
    item("conflicts", "Нет конфликтующих программ", not conflicts,
         "; ".join(conflicts) if conflicts else "конфликтов нет", False,
         "закройте официальный клиент")

    installed = None
    try:
        installed = json.loads(INSTALLED_JSON.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        if (BIN_DIR / "yandex-rclone-sync").exists():
            installed = {"version": "earlier", "installedAt": "", "legacy": True}

    cfg = {}
    try:
        cfg = json.loads(CONFIG_JSON.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        pass

    service_state = "inactive"
    res = _launchctl("print", f"gui/{os.getuid()}/{LAUNCHD_LABEL}", timeout=15)
    if res.returncode == 0:
        service_state = "active"

    free = None
    try:
        probe = cfg.get("localRoot") or str(HOME)
        free = shutil.disk_usage(probe).free
    except OSError:
        try:
            free = shutil.disk_usage(str(HOME)).free
        except OSError:
            free = None
    item("disk", "Свободное место", (free or 0) > 2 * 1024 ** 3,
         f"{round((free or 0) / 2 ** 30, 1)} ГБ свободно", True, "освободите место")

    required = [i for i in items if i["required"]]
    result = {
        "os": f"macOS {platform_version()}",
        "pkg": "brew",
        "arch": os.uname().machine if hasattr(os, "uname") else "arm64",
        "kde": False,
        "plasma6": False,
        "prefix": str(PREFIX),
        "installed": installed,
        "config": {
            "localRoot": cfg.get("localRoot", ""),
            "folders": cfg.get("folders", []),
            "intervalSeconds": cfg.get("intervalSeconds", 600),
            "conflictResolve": cfg.get("conflictResolve", "none"),
            "integration": cfg.get("integration", {}),
        },
        "access": bool(cfg.get("folders")) and RCLONE_CONF.exists(),
        "service": service_state,
        "deps": items,
        "deps_ok": all(i["ok"] for i in required),
        "free": free,
    }
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return 0


def _net_ok(host: str, port: int = 443) -> bool:
    try:
        with socket.create_connection((host, port), timeout=3):
            return True
    except OSError:
        return False


def platform_version() -> str:
    res = run(["sw_vers", "-productVersion"], timeout=10)
    return (res.stdout or "").strip() or ""


def stage_deps() -> int:
    install_rclone()
    install_python_deps()
    emit("done", ok=True)
    return 0


def stage_access() -> int:
    if not cloud_ready():
        die("нет доступа к облаку — подключите аккаунт заново")
    emit("done", ok=True)
    return 0


def stage_oauth(oauth_mode: str, client_id: str, client_secret: str) -> int:
    builtin = oauth_mode != "custom"
    if not builtin and (not client_id or not client_secret):
        die("для своего OAuth-приложения нужны Client ID и Client Secret")
    if oauth_setup(client_id, client_secret, builtin):
        emit("done", ok=True)
        return 0
    die("не удалось подключиться к Яндекс.Диску")
    return 1


def stage_webdav() -> int:
    login = os.environ.get("YD_WEBDAV_LOGIN", "")
    password = os.environ.get("YD_WEBDAV_PASSWORD", "")
    if webdav_setup(login, password):
        emit("done", ok=True)
        return 0
    die("WebDAV не отвечает — проверьте логин и пароль приложения")
    return 1


def stage_folders() -> int:
    binary = rclone_exec()
    if not binary:
        die("rclone не найден")
    if not cloud_ready():
        die("нет доступа к облаку — сначала подключите аккаунт")
    res = run([binary, "--config", str(RCLONE_CONF), "lsf", f"{REMOTE}:",
               "--dirs-only", "--recursive", "--max-depth", "6",
               "--exclude", "**/node_modules/**", "--exclude", "**/.venv/**",
               "--exclude", "**/venv/**", "--exclude", "**/__pycache__/**",
               "--exclude", "**/dist/**", "--exclude", "**/build/**",
               "--exclude", "**/_toolchain/**", "--exclude", "**/.deps/**"],
              timeout=600)
    items = [line.rstrip("/") for line in (res.stdout or "").splitlines() if line.strip()]
    emit("folders", items=items)
    return 0


def stage_install(args) -> int:
    global LOCAL_ROOT
    if not args.local_root:
        die("не выбрана локальная папка")
    local_root = os.path.expanduser(args.local_root)
    Path(local_root).mkdir(parents=True, exist_ok=True)
    LOCAL_ROOT = str(Path(local_root).resolve())

    if args.folders_file:
        try:
            folders = Path(args.folders_file).read_text(encoding="utf-8").splitlines()
        except OSError:
            die("не читается список папок")
    else:
        folders = (args.folders or "").split(",")
    folders = [f.strip() for f in folders if f.strip()]
    if not folders:
        die("не выбраны папки для синхронизации")

    if not cloud_ready() and not args.skip_oauth:
        die("доступ к Яндекс.Диску не настроен")

    install_files()

    interval_min = args.interval or 10
    try:
        interval_min = int(interval_min)
    except (TypeError, ValueError):
        interval_min = 10
    resolve, loser = "none", "pathname"
    if args.conflict == "newer":
        resolve = "newer"

    old_root = ""
    try:
        old_root = str(json.loads(CONFIG_JSON.read_text(encoding="utf-8")).get("localRoot") or "")
    except (OSError, ValueError):
        pass
    if args.clean_config:
        try:
            CONFIG_JSON.unlink()
        except OSError:
            pass
        shutil.rmtree(STATE_DIR / "bisync", ignore_errors=True)
        shutil.rmtree(STATE_DIR / "first-run", ignore_errors=True)
        log("чистая установка: старые настройки синхронизации удалены")

    write_config(LOCAL_ROOT, args.mount_point or "", interval_min * 60,
                 folders, resolve, loser)

    # Сохраняем выбранную интеграцию.
    try:
        cfg = json.loads(CONFIG_JSON.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        cfg = {}
    cfg["integration"] = {
        "autostart": args.autostart or "on",
        "panelWidget": args.panel_widget or "on",
        "finder": args.dolphin or "on",
        "desktopShortcut": bool(args.desktop_shortcut),
    }
    CONFIG_JSON.write_text(json.dumps(cfg, ensure_ascii=False, indent=2) + "\n",
                           encoding="utf-8")

    if old_root and old_root != LOCAL_ROOT:
        shutil.rmtree(STATE_DIR / "bisync", ignore_errors=True)
        shutil.rmtree(STATE_DIR / "first-run", ignore_errors=True)
        log("локальная папка изменилась — состояние bisync сброшено")

    want_tray = (args.panel_widget or "on") != "off"
    want_finder = (args.dolphin or "on") != "off"
    if want_tray:
        install_python_deps()
    enable_services(args.autostart or "on", want_tray=want_tray, want_finder=want_finder)

    emit("done", ok=True, localRoot=LOCAL_ROOT,
         folders=_normalize_folders(folders), panelAdded=want_tray)
    return 0


def stage_uninstall(args) -> int:
    last_root = ""
    try:
        last_root = str(json.loads(CONFIG_JSON.read_text(encoding="utf-8")).get("localRoot") or "")
    except (OSError, ValueError):
        pass
    purge = bool(args.purge_data) and not args.keep_data
    do_uninstall(purge=purge, last_local_root=last_root)
    emit("done", ok=True)
    return 0


# ---------- CLI ----------

def parse_args(argv):
    parser = argparse.ArgumentParser(add_help=True, description=APP)
    parser.add_argument("--stage", default="")
    parser.add_argument("--payload", default="")
    parser.add_argument("--prefix", default=str(HOME))
    parser.add_argument("--payload-sha", default="")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--local-root", default="")
    parser.add_argument("--mount-point", default="")
    parser.add_argument("--interval", default="")
    parser.add_argument("--folders", default="")
    parser.add_argument("--folders-file", default="")
    parser.add_argument("--conflict", default="")
    parser.add_argument("--client-id", default="")
    parser.add_argument("--client-secret", default="")
    parser.add_argument("--rclone-conf", default="")
    parser.add_argument("--oauth-mode", default="builtin")
    parser.add_argument("--autostart", default="on")
    parser.add_argument("--panel-widget", default="on")
    parser.add_argument("--dolphin", default="on")
    parser.add_argument("--desktop-shortcut", action="store_true")
    parser.add_argument("--clean-config", action="store_true")
    parser.add_argument("--skip-deps", action="store_true")
    parser.add_argument("--skip-rclone", action="store_true")
    parser.add_argument("--skip-oauth", action="store_true")
    parser.add_argument("--skip-service", action="store_true")
    parser.add_argument("--purge-data", action="store_true")
    parser.add_argument("--keep-data", action="store_true")
    parser.add_argument("--version", action="store_true")
    return parser.parse_args(argv)


def main(argv) -> int:
    global JSON_MODE, WORKDIR, PREFIX, PAYLOAD_SHA, APP_VERSION
    args = parse_args(argv)
    JSON_MODE = bool(args.json)
    PREFIX = os.path.expanduser(args.prefix or str(HOME))
    PAYLOAD_SHA = args.payload_sha or ""
    if args.payload:
        WORKDIR = Path(args.payload).resolve()
    try:
        APP_VERSION = (WORKDIR / "VERSION").read_text(encoding="utf-8").strip() or APP_VERSION
    except OSError:
        pass

    if args.version:
        print(APP_VERSION)
        return 0

    stage = args.stage
    if not stage:
        print(f"{APP} — macOS-движок установки. Используйте --stage ...")
        return 0
    try:
        if stage == "check":
            return stage_check()
        if stage == "deps":
            return stage_deps()
        if stage == "access":
            return stage_access()
        if stage == "oauth":
            return stage_oauth(args.oauth_mode, args.client_id, args.client_secret)
        if stage == "webdav":
            return stage_webdav()
        if stage == "folders":
            return stage_folders()
        if stage == "install":
            return stage_install(args)
        if stage == "uninstall":
            return stage_uninstall(args)
        die(f"неизвестный этап: {stage}")
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001
        die(str(exc))
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
