import base64
import hashlib
import hmac
import io
import json
import os
import threading
import time
import unittest
import urllib.error
import urllib.request
from unittest import mock

import agent_workspace_runner as aw
from agent_workspace_runner import HttpResponse, channel, reading

SECRET = "whsec_" + base64.b64encode(b"test-webhook-secret").decode()
OTHER = "whsec_" + base64.b64encode(b"other").decode()
FIXTURES = os.path.join(os.path.dirname(__file__), "..", "..", "fixtures", "delivery")


def fixture(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as file:
        return file.read()


def event_body(kind, request_id, event_id, **data):
    """A ``reply.*`` event, as the server pushes it."""
    return json.dumps(
        {
            "type": kind,
            "timestamp": "2026-11-17T10:00:00Z",
            "id": event_id,
            "cursor": f"c-{event_id}",
            "reason": "reply_required",
            "data": {"thing": {"kind": "reply_request", "id": request_id}, "conversationId": "c", "generation": 3, **data},
        }
    )


def signed(body, timestamp=None, secret=SECRET):
    """Signed the Standard Webhooks way, as a push to a ``standard`` connection."""
    timestamp = str(int(time.time()) if timestamp is None else timestamp)
    event_id = json.loads(body)["id"]
    return {
        "webhook-id": event_id,
        "webhook-timestamp": timestamp,
        "webhook-signature": aw.sign_standard(secret, event_id, timestamp, body),
    }


class FakeMcp:
    """An MCP endpoint in memory: a session, then tool answers from `tools`."""

    def __init__(self, tools, sse=False):
        self.tools = tools
        self.sse = sse
        self.calls = []
        self.sessions = []

    def __call__(self, url, headers, body):
        message = json.loads(body)
        self.sessions.append(headers.get("mcp-session-id"))
        assert headers["authorization"] == "Bearer test-token"
        if message["method"] == "initialize":
            answer = {"jsonrpc": "2.0", "id": message["id"], "result": {"protocolVersion": "2025-06-18"}}
            return HttpResponse(200, {"content-type": "application/json", "mcp-session-id": "s1"}, json.dumps(answer).encode())
        if "id" not in message:
            return HttpResponse(202, {}, b"")
        name, args = message["params"]["name"], message["params"]["arguments"]
        self.calls.append((name, args))
        payload = self.tools(name, args)
        result = {"content": [{"type": "text", "text": json.dumps(payload)}], "structuredContent": payload}
        answer = json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result})
        if self.sse:
            return HttpResponse(200, {"content-type": "text/event-stream"}, f"event: message\ndata: {answer}\n\n".encode())
        return HttpResponse(200, {"content-type": "application/json"}, answer.encode())


def request(request_id, text, follows=None):
    item = {
        "requestId": request_id,
        "messageId": f"m-{request_id}",
        "messageExcerpt": text[:20],
        "generation": 3,
        "status": "claimed",
        "replyConversationId": "thread-1",
        "followsRequestId": follows,
    }
    return {
        "outcome": "ok",
        "value": {
            "request": item,
            "recentMessages": [{"id": f"m-{request_id}", "text": text}],
            "instructions": "",
            "session": None,
        },
    }


class PushTests(unittest.TestCase):
    def test_genuine_push_verifies(self):
        body = event_body("reply.requested", "r1", "evt_1")
        self.assertEqual(aw.reply_request_id(aw.verify_push(SECRET, signed(body), body)), "r1")
        self.assertEqual(aw.verify_push([OTHER, SECRET], signed(body), body)["id"], "evt_1")

    def test_tampered_stale_unsigned_or_wrong_secret_fail(self):
        body = event_body("reply.requested", "r1", "evt_1")
        with self.assertRaises(aw.PushError):
            aw.verify_push(SECRET, signed(body), body.replace("r1", "r2"))
        with self.assertRaises(aw.PushError):
            aw.verify_push(SECRET, signed(body, timestamp=int(time.time()) - 301), body)
        with self.assertRaises(aw.PushError):
            aw.verify_push(SECRET, {}, body)
        with self.assertRaises(aw.PushError):
            aw.verify_push(SECRET, signed(body, secret=OTHER), body)

    def test_the_published_fixtures_verify(self):
        standard = json.loads(fixture("webhook-standard.json"))
        now = int(standard["headers"]["webhook-timestamp"])
        event = aw.verify_push(standard["secret"], standard["headers"], standard["body"], now=now)
        self.assertEqual(event["type"], "message.mentioned")

    def test_a_server_secret_in_the_url_safe_alphabet_verifies(self):
        # The server makes secrets as unpadded URL-safe base64.
        secret = "whsec_" + base64.urlsafe_b64encode(bytes(range(250, 256)) * 5 + b"\xfb\xff").decode().rstrip("=")
        body = json.dumps({"type": "ping", "id": "evt_1"})
        timestamp = str(int(time.time()))
        headers = {
            "webhook-id": "evt_1",
            "webhook-timestamp": timestamp,
            "webhook-signature": aw.sign_standard(secret, "evt_1", timestamp, body),
        }
        self.assertEqual(aw.verify_push(secret, headers, body)["type"], "ping")
        key = bytes(range(250, 256)) * 5 + b"\xfb\xff"
        digest = hmac.new(key, f"evt_1.{timestamp}.{body}".encode(), hashlib.sha256).digest()
        self.assertEqual(headers["webhook-signature"], "v1," + base64.b64encode(digest).decode())

    def test_events_are_handled_once(self):
        deduper = aw.Deduper(limit=2)
        self.assertTrue(deduper.first("a"))
        self.assertFalse(deduper.first("a"))
        deduper.first("b")
        deduper.first("c")
        self.assertTrue(deduper.first("a"))


class SettingsTests(unittest.TestCase):
    def test_settings_come_off_the_last_line(self):
        prompt, settings = aw.parse_settings("Fix the bug\nSettings: model=m1 reasoning=high speed=fast")
        self.assertEqual(prompt, "Fix the bug")
        self.assertEqual(settings, {"model": "m1", "reasoning": "high", "speed": "fast"})
        self.assertEqual(aw.parse_settings("no settings here"), ("no settings here", {}))
        self.assertEqual(aw.strip_leading_mentions("@bot, @other: do it"), "do it")


class McpTests(unittest.TestCase):
    def test_json_and_sse_answers(self):
        for sse in (False, True):
            fake = FakeMcp(lambda name, args: {"outcome": "ok", "value": {"requests": [], "guidance": ""}}, sse=sse)
            client = aw.McpClient("https://example.test/api/v1/mcp", "test-token", transport=fake)
            tools = aw.ReplyTools(client)
            self.assertEqual(tools.inbox_list(), [])
            self.assertEqual(tools.inbox_list(5), [])
            self.assertEqual(fake.sessions, [None, "s1", "s1", "s1"])
            self.assertEqual(fake.calls[1], ("inbox_list", {"limit": 5}))

    def test_refusals_raise_tool_error(self):
        fake = FakeMcp(lambda name, args: {"outcome": "conflict", "message": "Stopped by Mischa"})
        tools = aw.ReplyTools(aw.McpClient("https://example.test/mcp", "test-token", transport=fake))
        with self.assertRaises(aw.ToolError) as caught:
            tools.send("r1", 0, "hi")
        self.assertEqual(caught.exception.outcome, "conflict")
        self.assertFalse(caught.exception.retryable)


class ClientNameTests(unittest.TestCase):
    """Some proxies refuse Python's own name for itself, so both transports say who they are."""

    def sent(self, call):
        requests = []

        def urlopen(request, timeout=None):
            requests.append(request)
            raise urllib.error.HTTPError(request.full_url, 403, "no", {}, io.BytesIO(b""))

        with mock.patch.object(urllib.request, "urlopen", urlopen):
            call()
        [request] = requests
        return request

    def test_both_transports_say_who_they_are(self):
        post = self.sent(lambda: aw._urllib_transport("https://example.test/mcp", {"accept": "a"}, b"{}"))
        get = self.sent(lambda: channel._urllib_open("https://example.test/events", {"accept": "a"}, 1))
        self.assertEqual((post.get_method(), get.get_method()), ("POST", "GET"))
        for request in (post, get):
            self.assertEqual(request.get_header("User-agent"), f"agent-workspace-runner/{aw.VERSION}")

    def test_a_name_the_caller_gives_is_kept_however_it_is_spelled(self):
        for name in ("User-Agent", "user-agent", "USER-AGENT"):
            post = self.sent(lambda: aw._urllib_transport("https://example.test/mcp", {name: "mine/1"}, b"{}"))
            get = self.sent(lambda: channel._urllib_open("https://example.test/events", {name: "mine/1"}, 1))
            self.assertEqual([post.get_header("User-agent"), get.get_header("User-agent")], ["mine/1", "mine/1"])

    def test_the_version_is_the_packages(self):
        with open(os.path.join(os.path.dirname(__file__), "..", "pyproject.toml"), encoding="utf-8") as file:
            self.assertIn(f'version = "{aw.VERSION}"', file.read())


class RunnerTests(unittest.TestCase):
    def test_claim_work_answer_stop_and_followups(self):
        claims = {"r1": request("r1", "@bot fix it\nSettings: model=m1"), "r2": request("r2", "also this", follows="r1")}

        def tools(name, args):
            if name == "reply_claim":
                return claims[args["requestId"]]
            if name == "reply_send" and args["requestId"] == "r1":
                return {"outcome": "conflict", "message": "stopped"}
            return {"outcome": "ok", "value": {"requestId": args.get("requestId"), "status": "ok"}}

        fake = FakeMcp(tools)
        seen = {}
        followup_seen = threading.Event()
        started = threading.Event()

        def on_request(context):
            seen["prompt"], seen["settings"] = context.prompt, context.settings
            context.bind_session("session-9")
            context.progress("Working")

            def on_followup(followup):
                seen["followup"] = followup.prompt
                followup.pass_()
                followup_seen.set()

            context.on_followup(on_followup)
            started.set()
            self.assertTrue(context.stopped.wait(5))
            try:
                context.reply("too late")
            except aw.ToolError as error:
                seen["late"] = error.outcome

        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", on_request, webhook_secret=SECRET, transport=fake)

        def wake(event, request_id, delivery, **extra):
            body = event_body(event, request_id, delivery, **extra)
            return runner.receive(signed(body), body)

        self.assertEqual(wake("reply.requested", "r1", "d1"), 204)
        self.assertEqual(wake("reply.requested", "r1", "d1"), 204)  # a retry: ignored
        self.assertTrue(started.wait(5))
        wake("reply.followup", "r2", "d2", followsRequestId="r1")
        self.assertTrue(followup_seen.wait(5))
        wake("reply.cancelled", "r1", "d3")
        deadline = time.time() + 5
        while time.time() < deadline and "late" not in seen:
            time.sleep(0.01)

        self.assertEqual(seen["prompt"], "fix it")
        self.assertEqual(seen["settings"], {"model": "m1"})
        self.assertEqual(seen["followup"], "also this")
        self.assertEqual(seen["late"], "conflict")
        names = [name for name, _ in fake.calls]
        self.assertEqual(names.count("reply_claim"), 2)
        self.assertIn(("session_bind", {"conversationId": "thread-1", "externalRef": "session-9", "harness": "custom"}), fake.calls)
        self.assertIn(("reply_progress_report", {"requestId": "r1", "generation": 3, "status": "Working"}), fake.calls)
        self.assertIn(("reply_pass", {"requestId": "r2", "generation": 3}), fake.calls)
        self.assertNotIn("reply_release", names)

    def test_bad_signature_is_refused(self):
        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", lambda c: None, webhook_secret=SECRET, transport=FakeMcp(lambda n, a: {}))
        body = event_body("reply.requested", "r1", "evt_1")
        self.assertEqual(runner.receive(signed(body, secret=OTHER), body), 401)

    def test_a_test_push_is_answered_and_claims_nothing(self):
        fake = FakeMcp(lambda n, a: {})
        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", lambda c: None, webhook_secret=SECRET, transport=fake)
        body = json.dumps({"type": "ping", "id": "evt_ping", "timestamp": "now", "cursor": None, "data": {}})
        self.assertEqual(runner.receive(signed(body), body), 204)
        self.assertEqual(fake.calls, [])

    def test_the_listener_answers_pushes(self):
        import urllib.error
        import urllib.request

        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", lambda c: None, webhook_secret=SECRET, transport=FakeMcp(lambda n, a: {}))
        server = runner.listen(0)
        try:
            body = event_body("reply.cancelled", "r9", "evt_9")
            url = f"http://127.0.0.1:{server.server_address[1]}/wake"
            with urllib.request.urlopen(urllib.request.Request(url, body.encode(), signed(body), method="POST")) as answer:
                self.assertEqual(answer.status, 204)
            with self.assertRaises(urllib.error.HTTPError) as caught:
                urllib.request.urlopen(urllib.request.Request(url, body.encode(), {}, method="POST"))
            self.assertEqual(caught.exception.code, 401)
        finally:
            server.shutdown()
            server.server_close()

    def test_a_claim_that_gets_no_answer_is_tried_again_and_runs_once(self):
        claims = []

        def tools(name, args):
            if name == "reply_claim":
                claims.append(args["requestId"])
                if len(claims) == 1:
                    return {"outcome": "temporarily_unavailable", "message": "busy"}
                return request("r1", "go")
            return {"outcome": "ok", "value": {}}

        ran = []
        runner = aw.Runner(
            "https://example.test/mcp", "test-token", "custom", lambda context: ran.append(context.request_id),
            transport=FakeMcp(tools), claim_retry_delays=(0.001,),
        )
        runner.dispatch({"requestId": "r1"})
        self.assertEqual((claims, ran), (["r1", "r1"], ["r1"]))

        # A refusal is an answer: not asked again.
        refusing = FakeMcp(lambda name, args: {"outcome": "conflict", "message": "someone else has it"})
        other = aw.Runner(
            "https://example.test/mcp", "test-token", "custom", lambda context: None,
            transport=refusing, claim_retry_delays=(0.001, 0.001),
        )
        with self.assertRaises(aw.ToolError):
            other.dispatch({"requestId": "r2"})
        self.assertEqual(len(refusing.calls), 1)

    def test_while_connected_a_waiting_request_no_event_brought_is_picked_up_once(self):
        inbox = [{"requestId": "r1", "status": "pending", "followsRequestId": None}]
        ran, failing = [], []

        def tools(name, args):
            if name == "inbox_list":
                return {"outcome": "ok", "value": {"requests": list(inbox)}}
            if name == "reply_claim":
                return request(args["requestId"], "go")
            if name == "reply_release":
                # As on the server: a released request leaves the inbox.
                inbox[:] = [item for item in inbox if item["requestId"] != args["requestId"]]
            return {"outcome": "ok", "value": {}}

        def on_request(context):
            if context.request_id == "r3":
                failing.append(context.request_id)
                raise RuntimeError("this one breaks the runner")
            ran.append(context.request_id)
            # Ended without a final reply: the request stays claimed.
            for item in inbox:
                if item["requestId"] == context.request_id:
                    item["status"] = "claimed"

        runner = aw.Runner(
            "https://example.test/mcp", "test-token", "custom", on_request,
            transport=FakeMcp(tools), opener=FakeEvents(stream=False), on_error=lambda error: None,
            reconcile_seconds=0.01,
        )
        stop = threading.Event()
        thread = threading.Thread(target=runner.connect, args=(stop,))
        thread.start()

        def wait_for(done):
            deadline = time.time() + 5
            while time.time() < deadline and not done():
                time.sleep(0.005)

        wait_for(lambda: len(ran) == 1)
        # A request arrives whose event never comes, and one whose work fails.
        inbox.append({"requestId": "r2", "status": "pending", "followsRequestId": None})
        inbox.append({"requestId": "r3", "status": "pending", "followsRequestId": None})
        wait_for(lambda: len(ran) == 2 and len(failing) == 1)
        time.sleep(0.08)
        self.assertEqual(sorted(ran), ["r1", "r2"], "each request once; claimed work is not started over")
        self.assertEqual(failing, ["r3"], "work that failed here was released and is left alone")
        # Someone asks again: the same request waits again, and its event is lost too.
        inbox.append({"requestId": "r3", "status": "pending", "followsRequestId": None})
        wait_for(lambda: len(failing) == 2)
        time.sleep(0.08)
        stop.set()
        thread.join(5)
        self.assertEqual(failing, ["r3", "r3"], "asked again, it runs again, once")

    def test_a_claim_whose_answer_was_lost_is_taken_up_again_and_a_request_past_the_first_page_is_found(self):
        first = {"requestId": "r1", "status": "pending", "followsRequestId": None}
        second = {"requestId": "r2", "status": "pending", "followsRequestId": None}
        # The claim on r1 and its one retry are taken by the server, and their answers never arrive.
        lost = [2]
        ran = []

        def tools(name, args):
            if name == "inbox_list":
                if args.get("cursor") == "page-2":
                    return {"outcome": "ok", "value": {"requests": [dict(second)], "nextCursor": None}}
                return {"outcome": "ok", "value": {"requests": [dict(first)], "nextCursor": "page-2"}}
            if name == "reply_claim":
                item = first if args["requestId"] == "r1" else second
                item["status"] = "claimed"
                if item is first and lost[0] > 0:
                    lost[0] -= 1
                    raise ConnectionError("the connection dropped")
                return request(args["requestId"], "go")
            return {"outcome": "ok", "value": {}}

        runner = aw.Runner(
            "https://example.test/mcp", "test-token", "custom", lambda context: ran.append(context.request_id),
            transport=FakeMcp(tools), opener=FakeEvents(stream=False), on_error=lambda error: None,
            reconcile_seconds=0.01, claim_retry_delays=(0.001,),
        )
        stop = threading.Event()
        thread = threading.Thread(target=runner.connect, args=(stop,))
        thread.start()
        deadline = time.time() + 5
        while time.time() < deadline and len(ran) < 2:
            time.sleep(0.005)
        time.sleep(0.08)
        stop.set()
        thread.join(5)
        self.assertEqual(sorted(ran), ["r1", "r2"], "both ran, each once")

    def test_an_error_releases_the_request(self):
        fake = FakeMcp(lambda name, args: request("r1", "go") if name == "reply_claim" else {"outcome": "ok", "value": {}})
        errors = []

        def on_request(context):
            raise RuntimeError("boom")

        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", on_request, transport=fake, on_error=errors.append)
        runner.dispatch({"requestId": "r1"})
        self.assertEqual(fake.calls[-1], ("reply_release", {"requestId": "r1", "reason": "The runner hit an error and stopped.", "generation": 3}))
        self.assertEqual(len(errors), 1)


class LiveAnswerTests(unittest.TestCase):
    """What people see while an agent works, and the questions it asks."""

    def runner(self, tools, on_request):
        return aw.Runner(
            "https://example.test/mcp", "test-token", "custom", on_request,
            transport=FakeMcp(tools), on_error=lambda error: None,
        )

    def test_an_answer_is_streamed_whole_and_nothing_follows_the_reply(self):
        calls = []

        def tools(name, args):
            if name == "reply_claim":
                return request("r1", "go")
            calls.append((name, args))
            return {"outcome": "ok", "value": {}}

        def on_request(context):
            for end in range(1, 40):
                context.stream("x" * end)
            deadline = time.time() + 5
            while time.time() < deadline and ("reply_stream", {"requestId": "r1", "generation": 3, "text": "x" * 39}) not in calls:
                time.sleep(0.01)
            context.stream("x" * 40)
            context.reply("x" * 41)
            context.stream("late")

        self.runner(tools, on_request).dispatch({"requestId": "r1"})
        time.sleep(0.05)
        self.assertIn(("reply_stream", {"requestId": "r1", "generation": 3, "text": "x" * 39}), calls)
        self.assertLess(len(calls), 10)  # not one call a word
        self.assertEqual(calls[-1][0], "reply_send")

    def test_a_message_on_the_way_takes_the_place_of_what_was_streamed(self):
        calls = []

        def tools(name, args):
            if name == "reply_claim":
                return request("r1", "go")
            calls.append((name, args.get("text")))
            return {"outcome": "ok", "value": {}}

        def on_request(context):
            context.interim("No words shown yet.")
            context.stream("The plan is")
            deadline = time.time() + 5
            while time.time() < deadline and ("reply_stream", "The plan is") not in calls:
                time.sleep(0.01)
            context.interim("The plan is ready.")
            context.reply("Done.")

        self.runner(tools, on_request).dispatch({"requestId": "r1"})
        self.assertEqual(
            calls,
            [("reply_send", "No words shown yet."), ("reply_stream", "The plan is"), ("reply_send", "The plan is ready."),
             ("reply_stream", ""), ("reply_send", "Done.")],
        )

    def test_an_answer_can_hand_work_in_with_what_changed(self):
        calls = []

        def tools(name, args):
            if name == "reply_claim":
                return request("r1", "go")
            calls.append((name, args))
            return {"outcome": "ok", "value": {}}

        self.runner(tools, lambda context: context.reply("Here it is", changes=["A larger title"], title="The cover")).dispatch({"requestId": "r1"})
        review = {"changes": ["A larger title"], "title": "The cover"}
        self.assertEqual(calls, [("reply_send", {"requestId": "r1", "generation": 3, "text": "Here it is", "review": review})])

    def test_steps_are_shown_without_a_run_and_become_a_line_on_an_older_server(self):
        for older in (False, True):
            calls = []

            def tools(name, args):
                if name == "reply_claim":
                    return request("r1", "go")
                calls.append((name, args))
                if older and "steps" in args:
                    return {"outcome": "invalid_request", "field": "steps"}
                return {"outcome": "ok", "value": {}}

            def on_request(context):
                step = context.step("Read the notes", kind="read", detail="docs/notes.md")
                context.step("Read the notes", step, state="done")

            self.runner(tools, on_request).dispatch({"requestId": "r1"})
            first = calls[0][1]["steps"][0]
            self.assertEqual({k: first[k] for k in ("title", "kind", "detail")}, {"title": "Read the notes", "kind": "read", "detail": "docs/notes.md"})
            lines = [args["status"] for _, args in calls if "status" in args]
            self.assertEqual(lines, ["Read the notes"] if older else [])
            if not older:
                self.assertEqual(calls[1][1]["steps"], [{"id": first["id"], "title": "Read the notes", "state": "done"}])

    def ask(self, settled, **asking):
        """What `ask` gives when the card ends as `settled`, and the calls it made."""
        calls, given = [], []
        card = {"id": "q1", "status": "open"}

        def tools(name, args):
            if name == "reply_claim":
                return request("r1", "go")
            calls.append((name, args))
            if name == "request_create":
                return {"outcome": "ok", "value": dict(card)}
            if name == "request_get":
                return {"outcome": "ok", "value": {"request": dict(card), "mayAnswer": False}}
            return {"outcome": "ok", "value": {}}

        runner = self.runner(tools, lambda context: given.append(context.ask("Deploy it?", **asking)))
        work = threading.Thread(target=runner.dispatch, args=({"requestId": "r1"},))
        work.start()
        deadline = time.time() + 5
        while time.time() < deadline and not any(name == "request_create" for name, _ in calls):
            time.sleep(0.005)
        if settled == "stop":
            runner.dispatch({"requestId": "r1", "cancelled": True})
        else:
            card.update(settled)
            runner.channel.deliver({"id": "e1", "type": "request.answered", "data": {"thing": {"kind": "request", "id": "q1"}}})
        work.join(5)
        self.assertFalse(work.is_alive())
        return given[0], calls

    def test_a_question_gives_the_picked_answer(self):
        picked, calls = self.ask({"status": "answered", "answer": {"optionId": "approve"}})
        self.assertEqual(picked, "approve")
        name, asked = calls[0]
        self.assertEqual(name, "request_create")
        self.assertEqual(asked["conversationId"], "thread-1")
        self.assertEqual(asked["context"], {"replyRequestId": "r1"})
        self.assertEqual([option["style"] for option in asked["options"]], ["approve", "deny"])
        self.assertFalse(asked["allowText"])

        picked, _ = self.ask({"status": "answered", "answer": {"optionId": "option-2"}}, options=["Now", "Tonight"])
        self.assertEqual(picked, "Tonight")
        typed, _ = self.ask({"status": "answered", "answer": {"text": "After lunch"}}, options=["Now"], allow_text=True)
        self.assertEqual(typed, "After lunch")

    def test_a_question_nobody_answers_is_none(self):
        self.assertIsNone(self.ask({"status": "expired"}, timeout=5)[0])
        self.assertIsNone(self.ask({"status": "cancelled"})[0])
        stopped, calls = self.ask("stop")
        self.assertIsNone(stopped)
        self.assertEqual(calls[-1], ("request_cancel", {"requestId": "q1"}))


class ReadingTests(unittest.TestCase):
    def test_every_agent_reads_the_same(self):
        path = os.path.join(os.path.dirname(__file__), "..", "..", "fixtures", "reading", "cases.json")
        with open(path, encoding="utf-8") as handle:
            fixtures = json.load(handle)
        for case in fixtures["cases"]:
            with self.subTest(case["name"]):
                self.assertEqual(
                    reading.background(case["claim"], case["mark"], frozenset(case["seen"]), case["me"]), case["background"]
                )
                self.assertEqual(reading.said(reading.asked_message(case["claim"])), case["asked"])
                self.assertEqual(reading.team_words(case["claim"]), case.get("team"))
                self.assertEqual(reading.answer_words(case["claim"]), case.get("answer"))
                if "unsent" in case:
                    self.assertEqual(reading.said_meanwhile(case["unsent"]), case["meanwhile"])
        for says in fixtures["says"]:
            with self.subTest(says["said"]):
                self.assertEqual(reading.in_thread(says["said"]), (says["inThread"], says["text"]))
                self.assertEqual(reading.being_written(says["said"])[1], says["showing"])

    def test_only_the_word_alone_says_nothing(self):
        for text in ("NOTHING_TO_ADD", " `NOTHING_TO_ADD`.\n"):
            self.assertTrue(reading.says_nothing(text))
        for text in ("", None, "NOTHING_TO_ADD, but look at this"):
            self.assertFalse(reading.says_nothing(text))


if __name__ == "__main__":
    unittest.main()

    def test_a_launched_request_reports_on_its_run(self):
        launched = request("r1", "go")
        launched["value"]["run"] = {"runId": "run-1", "state": "working"}
        plain = request("r2", "go")
        seen = {}

        def tools(name, args):
            if name == "reply_claim":
                return launched if args["requestId"] == "r1" else plain
            return {"outcome": "ok", "value": {}}

        fake = FakeMcp(tools)

        def on_request(context):
            seen[context.request_id] = context.run_id
            context.step("Reading the code")
            context.result("pull_request", "https://example.test/pr/1", "Fix it")
            context.reply("done")

        runner = aw.Runner("https://example.test/mcp", "test-token", "custom", on_request, transport=fake)
        runner.dispatch({"requestId": "r1"})
        runner.dispatch({"requestId": "r2"})
        self.assertEqual(seen, {"r1": "run-1", "r2": None})
        run_calls = [(name, args) for name, args in fake.calls if name.startswith("run_")]
        self.assertEqual([name for name, _ in run_calls], ["run_activity_report", "run_result_report"], "a request without a run reports nothing")
        activity = run_calls[0][1]["activities"][0]
        self.assertEqual((activity["kind"], activity["summary"]), ("step_started", "Reading the code"))
        self.assertEqual(run_calls[1][1], {"runId": "run-1", "results": [{"kind": "pull_request", "url": "https://example.test/pr/1", "title": "Fix it"}]})

    def test_session_bind_leaves_the_harness_out_when_there_is_none(self):
        fake = FakeMcp(lambda name, args: {"outcome": "ok", "value": {}})
        tools = aw.ReplyTools(aw.McpClient("https://example.test/mcp", "test-token", transport=fake))
        tools.session_bind("thread-1", "session-1")
        self.assertEqual(fake.calls[-1], ("session_bind", {"conversationId": "thread-1", "externalRef": "session-1"}))


class FakeOpened:
    def __init__(self, status, content_type, body):
        self.status = status
        self.headers = {"content-type": content_type}
        self._body = io.BytesIO(body.encode() if isinstance(body, str) else body)

    def readline(self):
        return self._body.readline()

    def read(self):
        return self._body.read()

    def close(self):
        pass


class FakeEvents:
    """The events address: the first read answers the fixture, later ones nothing."""

    def __init__(self, stream):
        self.stream = stream
        self.reads = []

    def __call__(self, url, headers, timeout):
        if url.endswith("/files/f1"):
            return FakeOpened(200, "text/plain", "hello")
        self.reads.append((headers.get("accept"), headers.get("last-event-id"), url))
        streamed = self.stream and headers.get("accept") == "text/event-stream"
        if len(self.reads) > 1:
            if streamed:
                return FakeOpened(200, "text/event-stream", ": stream open\n\n")
            return FakeOpened(200, "application/json", json.dumps({"events": [], "nextCursor": "c-none", "hasMore": False}))
        if streamed:
            return FakeOpened(200, "text/event-stream", fixture("stream.txt"))
        return FakeOpened(200, "application/json", fixture("poll-page.json"))


class ChannelTests(unittest.TestCase):
    CURSOR = "c1.AAAAAAAAAAAAAAAAAAAAAQAAAAAAAAAq.example"

    def read_with(self, stream):
        events = FakeEvents(stream)
        saved = []
        heard = []
        states = []

        class Store:
            def load(self):
                return None

            def save(self, cursor):
                saved.append(cursor)

        channel = aw.WorkspaceChannel(
            "https://aw.example", "test-token", None, cursor=Store(), opener=events, on_state=states.append
        )
        channel.on("message.*", heard.append)
        stop = threading.Event()
        thread = threading.Thread(target=channel.connect, args=(stop,))
        thread.start()
        deadline = time.time() + 5
        while time.time() < deadline and len(events.reads) < 2:
            time.sleep(0.01)
        stop.set()
        thread.join(5)
        self.assertEqual([event["type"] for event in heard], ["message.mentioned"])
        self.assertEqual(saved[0], self.CURSOR)
        accept, last_event_id, url = events.reads[1]
        if stream:
            self.assertEqual(last_event_id, self.CURSOR)
        else:
            self.assertIn("cursor=" + self.CURSOR, url)
        self.assertIn("streaming" if stream else "polling", states)
        self.assertEqual(states[-1], "closed")

    def test_a_handler_that_raises_is_tried_again_and_a_failed_event_is_handled_when_it_comes_again(self):
        errors = []
        channel = aw.WorkspaceChannel(
            "https://aw.example", "test-token", None, retry_delays=(0.001,), on_error=errors.append
        )
        counts = {"flaky": 0, "broken": 0, "healthy": 0}

        def flaky(event):
            counts["flaky"] += 1
            if counts["flaky"] == 1:
                raise RuntimeError("not yet")

        def broken(event):
            counts["broken"] += 1
            if counts["broken"] <= 2:
                raise RuntimeError("still down")

        def healthy(event):
            counts["healthy"] += 1

        channel.on("reply.requested", flaky).on("message.mentioned", broken).on("message.created", healthy)

        # Raised once: tried again, handled, and a repeat is ignored.
        asked = json.loads(event_body("reply.requested", "r1", "evt-1"))
        channel.deliver(asked)
        channel.deliver(asked)
        self.assertEqual(counts["flaky"], 2)

        # Every try raises: the channel reads on, and the same event coming
        # again is handled then.
        mention = json.loads(event_body("message.mentioned", "m1", "evt-2"))
        channel.deliver(mention)
        self.assertEqual(counts["broken"], 2)
        self.assertEqual(channel.cursor, mention["cursor"])
        channel.deliver(json.loads(event_body("message.created", "m2", "evt-3")))
        self.assertEqual(counts["healthy"], 1)
        channel.deliver({**mention, "cursor": None})
        self.assertEqual(counts["broken"], 3, "run again, since it never succeeded")
        channel.deliver({**mention, "cursor": None})
        self.assertEqual(counts["broken"], 3, "and once it has, a repeat is ignored")
        self.assertEqual(len(errors), 3)

    def test_reads_a_stream_once_each_and_keeps_its_place(self):
        self.read_with(stream=True)

    def test_long_polls_where_nothing_streams(self):
        self.read_with(stream=False)

    def test_talks_through_the_tools_and_fetches_files_by_link(self):
        answers = {
            "reply_send": {"outcome": "ok", "value": {"messageId": "m1"}},
            "message_send": {"outcome": "ok", "value": {"messageId": "m2"}},
            "message_update": {"outcome": "ok", "value": {}},
            "message_react": {"outcome": "ok", "value": {}},
            "reply_progress_report": {"outcome": "ok", "value": {}},
            "file_link_get": {
                "outcome": "ok",
                "value": {"url": "https://aw.example/files/f1", "name": "note.txt", "contentType": "text/plain"},
            },
        }
        fake = FakeMcp(lambda name, args: answers.get(name, {"outcome": "not_found"}))
        channel = aw.WorkspaceChannel(
            "https://aw.example", "test-token", aw.McpClient("https://aw.example/api/v1/mcp", "test-token", fake), opener=FakeEvents(False)
        )
        self.assertEqual(
            channel.send("c", "done", reply={"requestId": "r1", "generation": 2}, client_message_id="mine-1", attachment_ids=["f9"]),
            "m1",
        )
        self.assertEqual(channel.send("c", "hello", client_message_id="mine-2"), "m2")
        channel.edit("m2", "hello again")
        channel.react("m2", "👀")
        channel.typing("r1", 2, "Reading")
        self.assertEqual(channel.download("f1"), ("note.txt", "text/plain", b"hello"))
        self.assertEqual(
            fake.calls,
            [
                ("reply_send", {"requestId": "r1", "generation": 2, "text": "done", "clientRequestId": "mine-1", "attachmentIds": ["f9"]}),
                ("message_send", {"conversationId": "c", "text": "hello", "clientRequestId": "mine-2"}),
                ("message_update", {"messageId": "m2", "text": "hello again"}),
                ("message_react", {"messageId": "m2", "emoji": "👀", "reacted": True}),
                ("reply_progress_report", {"requestId": "r1", "generation": 2, "status": "Reading"}),
                ("file_link_get", {"fileId": "f1"}),
            ],
        )
        with self.assertRaises(aw.ToolError):
            channel.delete("m2")
