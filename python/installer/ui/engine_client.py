"""Связь Qt-мастера с движком установки (engine.sh / engine.py)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from typing import Iterable

from PyQt6.QtCore import QObject, QProcess, QProcessEnvironment, pyqtSignal


def engine_program(payload: str) -> tuple[str, str]:
    """Возвращает (интерпретатор, путь к движку): engine.py на macOS, иначе engine.sh."""
    py_engine = os.path.join(payload, "engine.py")
    if sys.platform == "darwin" and os.path.exists(py_engine):
        return sys.executable or "python3", py_engine
    return "bash", os.path.join(payload, "engine.sh")


class EngineRunner(QObject):
    """Запускает один этап движка и превращает вывод в сигналы."""

    stage_event = pyqtSignal(dict)  # разобранная JSON-строка {"event": ...}
    log = pyqtSignal(str)         # человекочитаемый вывод (stderr)
    finished = pyqtSignal(bool, str)  # успех, последняя ошибка

    def __init__(self, payload: str, prefix: str, parent=None):
        super().__init__(parent)
        self.payload = payload
        self.prefix = prefix
        self._buf = ""
        self._err = ""
        self._proc: QProcess | None = None

    def running(self) -> bool:
        return self._proc is not None and self._proc.state() != QProcess.ProcessState.NotRunning

    def run(self, stage: str, extra: Iterable[str] = (), env: dict | None = None) -> None:
        self._buf = ""
        self._err = ""
        self._error = ""

        program, engine = engine_program(self.payload)
        proc = QProcess(self)
        proc.setProgram(program)
        args = [engine, "--stage", stage, "--json",
                "--payload", self.payload, "--prefix", self.prefix]
        args.extend(str(a) for a in extra)
        proc.setArguments(args)

        e = QProcessEnvironment.systemEnvironment()
        e.insert("PYTHONUNBUFFERED", "1")
        for key, value in (env or {}).items():
            e.insert(key, str(value))
        proc.setProcessEnvironment(e)

        proc.readyReadStandardOutput.connect(self._read_out)
        proc.readyReadStandardError.connect(self._read_err)
        proc.finished.connect(self._on_finished)
        self._proc = proc
        proc.start()

    def stop(self) -> None:
        if self._proc is not None:
            self._proc.kill()

    # ---- внутреннее ----
    def _read_out(self) -> None:
        if self._proc is None:
            return
        data = bytes(self._proc.readAllStandardOutput()).decode("utf-8", "replace")
        self._buf += data
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            self._handle_line(line.strip())

    def _read_err(self) -> None:
        if self._proc is None:
            return
        data = bytes(self._proc.readAllStandardError()).decode("utf-8", "replace")
        self._err += data
        for line in data.splitlines():
            if line.strip():
                self.log.emit(line.rstrip())

    def _handle_line(self, line: str) -> None:
        if not line:
            return
        if line.startswith("{"):
            try:
                data = json.loads(line)
            except ValueError:
                self.log.emit(line)
                return
            if isinstance(data, dict):
                if data.get("event") == "error":
                    self._error = str(data.get("text") or "")
                self.stage_event.emit(data)
            return
        self.log.emit(line)

    def _on_finished(self, code: int, _status) -> None:
        self._read_out()
        self._read_err()
        if self._buf.strip():
            self._handle_line(self._buf.strip())
            self._buf = ""
        ok = code == 0 and not self._error
        tail = self._error or ("код " + str(code) if code else "готово")
        self._proc = None
        self.finished.emit(ok, tail)


def check_system(payload: str, prefix: str, timeout: int = 45) -> dict:
    """Синхронная проверка системы (используется при старте мастера)."""
    program, engine = engine_program(payload)
    cmd = [program, engine, "--stage", "check", "--json",
           "--payload", payload, "--prefix", prefix]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return {"error": f"проверка не удалась: {exc}"}
    for line in reversed((proc.stdout or "").splitlines()):
        line = line.strip()
        if line.startswith("{"):
            try:
                return json.loads(line)
            except ValueError:
                continue
    return {"error": (proc.stderr or "не удалось разобрать ответ проверки").strip()[-400:]}
