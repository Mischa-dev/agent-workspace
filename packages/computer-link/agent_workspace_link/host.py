"""The calls a linked computer makes to its workspace (`/api/v1/host/…`)."""

from __future__ import annotations

import json
import socket
import urllib.error
import urllib.request
from typing import Any, Optional

from . import USER_AGENT

PROTOCOL = "2026-11"


class HostError(Exception):
    """The workspace refused a call, or couldn't be reached (``status`` 0)."""

    def __init__(self, status: int, code: str, message: str) -> None:
        super().__init__(message)
        self.status = status
        self.code = code

    @property
    def unlinked(self) -> bool:
        return self.code == "host_revoked"

    @property
    def passing(self) -> bool:
        """Whether trying again later may work."""
        return self.status == 0 or self.status == 429 or self.status >= 500


class HostClient:
    def __init__(self, origin: str, token: Optional[str] = None, opener: Any = None) -> None:
        self.origin = origin.rstrip("/")
        self._token = token
        self._open = opener or urllib.request.urlopen

    def _call(self, method: str, path: str, body: Any = None, timeout: float = 30) -> Any:
        headers = {
            "user-agent": USER_AGENT,
            "accept": "application/json",
            "aw-host-protocol": PROTOCOL,
        }
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            headers["content-type"] = "application/json"
        if self._token:
            headers["authorization"] = f"Bearer {self._token}"
        request = urllib.request.Request(self.origin + path, data=data, headers=headers, method=method)
        try:
            with self._open(request, timeout=timeout) as response:
                raw = response.read()
        except urllib.error.HTTPError as error:
            raise _refusal(error.code, error.read()) from None
        except (urllib.error.URLError, socket.timeout, ConnectionError, OSError) as error:
            raise HostError(0, "unreachable", f"Couldn't reach {self.origin}: {error}") from None
        return json.loads(raw) if raw else None

    def enrol(self, code: str, name: str, version: str, relink: Optional[str] = None) -> dict[str, Any]:
        body: dict[str, Any] = {
            "code": code,
            "host": {"name": name, "software": "agent-workspace-link", "version": version},
            "protocolVersions": [PROTOCOL],
        }
        if relink:
            body["relink"] = relink
        return self._call("POST", "/api/v1/hosts/enrol", body)

    def describe(self, description: dict[str, Any]) -> dict[str, Any]:
        return self._call("POST", "/api/v1/host/describe", description)

    def heartbeat(self, agents: list[dict[str, str]]) -> dict[str, Any]:
        return self._call("POST", "/api/v1/host/heartbeat", {"agents": agents})

    def agents(self) -> list[dict[str, Any]]:
        return self._call("GET", "/api/v1/host/agents")["agents"]

    def sign_in(self, reference: str) -> dict[str, Any]:
        return self._call("POST", "/api/v1/host/agents/credential", {"hostAgentRef": reference})

    def adopt(self, reference: str, token: str) -> dict[str, Any]:
        return self._call("POST", "/api/v1/host/agents/adopt", {"hostAgentRef": reference, "token": token})

    def commands(self, after: int, wait: int = 25) -> dict[str, Any]:
        return self._call("GET", f"/api/v1/host/commands?after={after}&wait={wait}", timeout=wait + 20)

    def command(self, command_id: str) -> dict[str, Any]:
        return self._call("GET", f"/api/v1/host/commands/{command_id}")

    def answer(self, command_id: str, outcome: str, **more: Any) -> dict[str, Any]:
        return self._call("POST", f"/api/v1/host/commands/{command_id}/ack", {"outcome": outcome, **more})

    def leave(self) -> None:
        self._call("POST", "/api/v1/host/leave", {})

    def program(self) -> bytes:
        request = urllib.request.Request(self.origin + "/link.pyz", headers={"user-agent": USER_AGENT})
        try:
            with self._open(request, timeout=60) as response:
                return response.read()
        except (urllib.error.URLError, socket.timeout, ConnectionError, OSError) as error:
            raise HostError(0, "unreachable", str(error)) from None


def _refusal(status: int, raw: bytes) -> HostError:
    try:
        body = json.loads(raw)
    except ValueError:
        body = {}
    if not isinstance(body, dict):
        body = {}
    code = str(body.get("code") or body.get("error") or status)
    return HostError(status, code, str(body.get("message") or f"The workspace answered {status}."))
