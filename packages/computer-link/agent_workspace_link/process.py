"""A program spoken to in lines of JSON on its standard input and output."""

from __future__ import annotations

import json
import os
import queue
import signal
import subprocess
import threading
from typing import Any, Mapping, Optional, Sequence

#: The longest line read: a program that never ends one can't fill memory.
MAX_LINE = 16 * 1024 * 1024


class ProgramError(Exception):
    """Why the program couldn't answer, in words for the person who asked."""


class Ended(Exception):
    """The program's process is gone."""


def child_environment(extra: Optional[Mapping[str, str]] = None) -> dict[str, str]:
    """This process's environment for a program, without the workspace's own
    settings and without the marks of an agent this one was started from."""
    kept = {
        name: value
        for name, value in os.environ.items()
        if not name.startswith(("AGENT_WORKSPACE_", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION"))
    }
    kept.update(extra or {})
    return kept


class LineProcess:
    def __init__(self, command: Sequence[str], cwd: str, env: Optional[Mapping[str, str]] = None) -> None:
        try:
            self._process = subprocess.Popen(
                list(command),
                cwd=cwd,
                env=dict(env) if env is not None else child_environment(),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=True,
            )
        except OSError as error:
            raise ProgramError(f"It couldn't be started: {error.strerror or error}.") from None
        self._lines: "queue.Queue[Optional[dict[str, Any]]]" = queue.Queue()
        self._errors: list[str] = []
        self._writing = threading.Lock()
        threading.Thread(target=self._read_output, daemon=True).start()
        threading.Thread(target=self._read_errors, daemon=True).start()

    def _read_output(self) -> None:
        assert self._process.stdout is not None
        try:
            while True:
                line = self._process.stdout.readline(MAX_LINE)
                if not line:
                    break
                try:
                    value = json.loads(line)
                except ValueError:
                    continue  # a program's stray print
                if isinstance(value, dict):
                    self._lines.put(value)
        except (OSError, ValueError):
            pass
        self._process.stdout.close()
        self._lines.put(None)

    def _read_errors(self) -> None:
        assert self._process.stderr is not None
        try:
            for line in self._process.stderr:
                self._errors.append(line.decode("utf-8", "replace").rstrip()[:500])
                del self._errors[:-20]
        except (OSError, ValueError):
            pass
        self._process.stderr.close()

    @property
    def alive(self) -> bool:
        return self._process.poll() is None

    def last_error(self) -> str:
        return next((line for line in reversed(self._errors) if line.strip()), "")

    def send(self, message: Mapping[str, Any]) -> None:
        assert self._process.stdin is not None
        data = json.dumps(message, ensure_ascii=False).encode() + b"\n"
        try:
            with self._writing:
                self._process.stdin.write(data)
                self._process.stdin.flush()
        except (OSError, ValueError):
            raise Ended() from None

    def read(self, timeout: float) -> Optional[dict[str, Any]]:
        """The next message, or None when none came in time."""
        try:
            value = self._lines.get(timeout=timeout)
        except queue.Empty:
            return None
        if value is None:
            self._lines.put(None)
            raise Ended()
        return value

    def close(self, grace: float = 3) -> None:
        """Ends the process and everything it started."""
        try:
            if self._process.stdin:
                self._process.stdin.close()
        except OSError:
            pass
        for how, wait in ((None, grace), (signal.SIGTERM, 2), (signal.SIGKILL, 2)):
            if how is not None:
                self._signal(how)
            try:
                self._process.wait(timeout=wait)
                break
            except subprocess.TimeoutExpired:
                continue
        # Whatever it left running in its group.
        self._signal(signal.SIGKILL)

    def _signal(self, how: int) -> None:
        try:
            os.killpg(self._process.pid, how)
        except (OSError, PermissionError):
            pass


class JsonRpc:
    """JSON-RPC over a :class:`LineProcess`: requests both ways and
    notifications, read by whoever is waiting."""

    def __init__(self, process: LineProcess) -> None:
        self.process = process
        self._next = 0

    def start(self, method: str, params: Mapping[str, Any]) -> int:
        self._next += 1
        self.process.send({"jsonrpc": "2.0", "id": self._next, "method": method, "params": params})
        return self._next

    def notify(self, method: str, params: Optional[Mapping[str, Any]] = None) -> None:
        message: dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        self.process.send(message)

    def answer(self, request: Mapping[str, Any], result: Any) -> None:
        self.process.send({"jsonrpc": "2.0", "id": request["id"], "result": result})

    def refuse(self, request: Mapping[str, Any]) -> None:
        self.process.send(
            {"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32601, "message": "not supported here"}}
        )

    def call(self, method: str, params: Mapping[str, Any], timeout: float = 60) -> Any:
        """Before any turn runs: a request answered while nothing else is asked."""
        import time

        wanted = self.start(method, params)
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            message = self.process.read(1)
            if message is None:
                continue
            if message.get("id") == wanted and "method" not in message:
                return result_of(message)
            if "id" in message and "method" in message:
                self.refuse(message)
        raise ProgramError("It didn't answer when it was started.")


class RpcRefused(Exception):
    def __init__(self, message: str, code: Any = None) -> None:
        super().__init__(message)
        self.code = code


def result_of(message: Mapping[str, Any]) -> Any:
    error = message.get("error")
    if isinstance(error, dict):
        raise RpcRefused(str(error.get("message") or "refused"), error.get("code"))
    return message.get("result")
