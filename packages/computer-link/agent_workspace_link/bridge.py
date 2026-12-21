"""The workspace's tools for a program on this computer: MCP on standard input
and output, passed on to the workspace as the agent. The sign-in is read from
its private file for each call, so no program is ever given it."""

from __future__ import annotations

import json
import re
import sys
import threading
import urllib.error
import urllib.request
from typing import Any, BinaryIO, Optional

from . import USER_AGENT
from .state import AgentHome

#: The link itself hears requests and answers them.
ANSWERING = re.compile(r"^(inbox_list|session_bind|reply_\w+)$")


class Bridge:
    def __init__(self, home: AgentHome, output: BinaryIO, opener: Any = None) -> None:
        self._home = home
        self._output = output
        self._open = opener or urllib.request.urlopen
        self._session: Optional[str] = None
        self._opening: Optional[dict[str, Any]] = None
        self._writing = threading.Lock()

    def run(self, lines: BinaryIO) -> None:
        calls = []
        for line in lines:
            try:
                message = json.loads(line)
            except ValueError:
                continue
            if not isinstance(message, dict):
                continue
            if message.get("method") != "tools/call":
                self.handle(message)
                continue
            # Calls made together are answered as each is done.
            call = threading.Thread(target=self.handle, args=(message,), daemon=True)
            call.start()
            calls = [other for other in calls if other.is_alive()] + [call]
        for call in calls:
            call.join(timeout=60)

    def handle(self, message: dict[str, Any]) -> None:
        method, wanted = message.get("method"), message.get("id")
        if method == "initialize":
            self._opening, self._session = message, None
        if method == "tools/call" and ANSWERING.match(str((message.get("params") or {}).get("name"))):
            text = "Your last message of this turn is posted as your answer. This tool isn't needed here."
            self._say({"jsonrpc": "2.0", "id": wanted, "result": {"content": [{"type": "text", "text": text}], "isError": True}})
            return
        try:
            answers = self._post(message)
        except _Problem as problem:
            if wanted is not None:
                self._say({"jsonrpc": "2.0", "id": wanted, "error": {"code": -32000, "message": str(problem)}})
            return
        for answer in answers:
            if method == "tools/list" and answer.get("id") == wanted and isinstance(answer.get("result"), dict):
                tools = answer["result"].get("tools") or []
                answer["result"]["tools"] = [tool for tool in tools if not ANSWERING.match(str(tool.get("name")))]
            self._say(answer)

    def _say(self, message: dict[str, Any]) -> None:
        data = json.dumps(message, ensure_ascii=False).encode() + b"\n"
        with self._writing:
            self._output.write(data)
            self._output.flush()

    def _post(self, message: dict[str, Any], again: bool = True) -> list[dict[str, Any]]:
        sign_in = self._home.sign_in()
        if not sign_in.get("token"):
            raise _Problem("This agent isn't signed in on this computer.")
        headers = {
            "authorization": f"Bearer {sign_in['token']}",
            "content-type": "application/json",
            "accept": "application/json, text/event-stream",
            "user-agent": USER_AGENT,
        }
        if self._session:
            headers["mcp-session-id"] = self._session
        request = urllib.request.Request(sign_in["mcpUrl"], data=json.dumps(message).encode(), headers=headers, method="POST")
        try:
            with self._open(request, timeout=300) as response:
                self._session = response.headers.get("mcp-session-id") or self._session
                kind = response.headers.get("content-type") or ""
                body = response.read()
        except urllib.error.HTTPError as error:
            error.close()
            if error.code == 404 and self._session and self._opening and again and message is not self._opening:
                # The workspace restarted: open the session again, unseen.
                self._session = None
                self._post(self._opening, again=False)
                self._post({"jsonrpc": "2.0", "method": "notifications/initialized"}, again=False)
                return self._post(message, again=False)
            raise _Problem(f"The workspace answered {error.code}.") from None
        except OSError:
            raise _Problem("The workspace can't be reached right now.") from None
        if not body.strip():
            return []
        if "text/event-stream" in kind:
            found = []
            for block in re.split(r"\r?\n\r?\n", body.decode("utf-8", "replace")):
                data = "\n".join(line[5:].lstrip() for line in block.splitlines() if line.startswith("data:"))
                if data:
                    found.append(json.loads(data))
            return found
        value = json.loads(body)
        return value if isinstance(value, list) else [value]


class _Problem(Exception):
    pass


def serve(home: AgentHome) -> None:
    Bridge(home, sys.stdout.buffer).run(sys.stdin.buffer)
