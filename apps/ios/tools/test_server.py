#!/usr/bin/env python3
"""Runs a real Agent Workspace server with made-up content, for the app's tests.

    test_server.py --binary <server> --web <built web app> --database <postgres url, no database name>

Makes a fresh database, starts the server on 127.0.0.1, signs up one person
with a password made for this run, and fills in a few chats and tasks through
the public API. Then it prints one line of JSON (the address, the login and
the ids the tests open) and keeps running until it is stopped.

Needs only Python and PostgreSQL's command-line tools.
"""

from __future__ import annotations

import argparse
import http.cookiejar
import json
import os
import pathlib
import secrets
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[3]
DATABASE = "aw_ios_tests"
LOGIN = "riley"


class Api:
    """The public API, signed in the way a browser is."""

    def __init__(self, origin: str) -> None:
        self.origin = origin
        self.cookies = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.cookies))
        self.workspace = ""

    def request(self, path: str, body: dict | None = None) -> dict:
        headers = {"origin": self.origin, "content-type": "application/json"}
        if body is not None:
            headers["idempotency-key"] = str(uuid.uuid4())
            headers["x-csrf-token"] = next(
                (c.value or "" for c in self.cookies if c.name.endswith("agent_workspace_csrf")), ""
            )
        request = urllib.request.Request(
            self.origin + path, None if body is None else json.dumps(body).encode(), headers
        )
        try:
            with self.opener.open(request, timeout=60) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            raise SystemExit(f"{path}: HTTP {error.code} {error.read().decode()}") from error

    def op(self, name: str, /, **body: object) -> dict:
        return self.request(f"/api/v2/w/{self.workspace}/ops/{name}", body)["value"]


def seed(api: Api, password: str) -> dict:
    api.request("/api/v1/auth/login", {"loginName": LOGIN, "password": password})
    api.workspace = api.request("/api/v1/auth/session")["organizations"][0]["id"]
    space = api.op("space_create", key="GARDEN", name="Garden", shape={})["id"]
    general = api.op("channel_create", projectId=space, name="planting")["id"]
    for text in (
        "The seeds came today: **peas**, beans and two kinds of squash.",
        "Plan for the week:\n\n1. Turn the compost\n2. Mark out the beds\n3. Plant the peas",
        "The water timer is set with `every: 2 days`.\n\n> It was every day, which was too much.",
    ):
        api.op("message_send", conversationId=general, text=text)
    quiet = api.op("channel_create", projectId=space, name="tools")["id"]
    api.op("message_send", conversationId=quiet, text="Who has the good spade?")
    task = api.op(
        "task_create",
        projectId=space,
        title="Mark out the vegetable beds",
        description="Four beds, **1.2 m** wide, with a path between each.",
        priority="high",
        assignee="me",
    )
    api.op("task_create", projectId=space, title="Mend the gate", priority="low", assignee="me")
    page = api.op("page_create", projectId=space, title="Planting calendar", body="Peas in March, beans in May.")
    return {"space": space, "channel": general, "task": task["workItemId"], "page": page["id"]}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True, type=pathlib.Path)
    parser.add_argument("--web", required=True, type=pathlib.Path)
    parser.add_argument("--database", required=True)
    parser.add_argument("--port", type=int, default=3900)
    parser.add_argument("--log", type=pathlib.Path, default=pathlib.Path("server.log"))
    options = parser.parse_args()

    base = options.database.rstrip("/")
    maintenance = f"--maintenance-db={base}/postgres"
    subprocess.run(["dropdb", "--force", "--if-exists", maintenance, DATABASE], check=True)
    subprocess.run(["createdb", maintenance, DATABASE], check=True)

    origin = f"http://127.0.0.1:{options.port}"
    with tempfile.TemporaryDirectory(prefix="aw-ios-") as home:
        # Only these reach the server, so nobody's own settings leak in.
        environment = {
            "PATH": os.environ["PATH"],
            "HOME": home,
            "AGENT_WORKSPACE_ENV": "development",
            "AGENT_WORKSPACE_DATABASE_URL": f"{base}/{DATABASE}",
            "AGENT_WORKSPACE_SERVER_ADDR": f"127.0.0.1:{options.port}",
            "AGENT_WORKSPACE_WEBHOOK_ADDR": f"127.0.0.1:{options.port + 1}",
            "AGENT_WORKSPACE_PUBLIC_ORIGIN": origin,
            "AGENT_WORKSPACE_ALLOWED_ORIGINS": origin,
            "AGENT_WORKSPACE_DATA_ROOT": f"{home}/data",
            "AGENT_WORKSPACE_PROVIDER_HOME_ROOT": f"{home}/data/codex/profiles",
            "AGENT_WORKSPACE_WEB_ROOT": str(options.web.resolve()),
            "AGENT_WORKSPACE_MINIMUM_FREE_BYTES": str(1024**3),
            "AGENT_WORKSPACE_LOG_FILTER": "agent_workspace=info,tower_http=warn",
        }
        binary = str(options.binary.resolve())
        password = f"ios-{secrets.token_urlsafe(18)}"
        subprocess.run(
            [sys.executable, str(ROOT / "apps/web/e2e/bootstrap-admin.py"), binary, "bootstrap-admin"]
            + ["--login-name", LOGIN, "--display-name", "Riley Park"]
            + ["--organization-name", "Park House", "--organization-slug", "park-house"],
            cwd=home, env=environment, input=f"{password}\n", text=True, check=True, stdout=sys.stderr,
        )
        with options.log.open("w") as log:
            server = subprocess.Popen([binary], cwd=home, env=environment, stdout=log, stderr=log)
            signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
            try:
                wait_until_ready(server, origin)
                ids = seed(Api(origin), password)
                print(json.dumps({"url": origin, "login": LOGIN, "password": password, **ids}), flush=True)
                return server.wait()
            finally:
                server.terminate()
                server.wait(20)


def wait_until_ready(server: subprocess.Popen, origin: str) -> None:
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if server.poll() is not None:
            raise SystemExit(f"the server stopped with {server.returncode}; see its log")
        try:
            with urllib.request.urlopen(f"{origin}/health/ready", timeout=5):
                return
        except OSError:
            time.sleep(0.25)
    raise SystemExit("the server didn't become ready; see its log")


if __name__ == "__main__":
    sys.exit(main())
