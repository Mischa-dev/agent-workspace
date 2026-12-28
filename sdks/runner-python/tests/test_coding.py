"""The coding agents against a stand-in for each program, which plays the
lines the real one writes and keeps what it was told."""

import json
import os
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

import agent_workspace_runner as aw
from agent_workspace_runner.coding import CodingAgent

from .test_runner import FakeMcp

STAND_IN = '''
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
runs = os.path.join(here, "runs.jsonl")
number = sum(1 for _ in open(runs)) if os.path.exists(runs) else 0
with open(runs, "a") as log:
    log.write(json.dumps({"argv": sys.argv[1:], "env": sorted(os.environ), "cwd": os.getcwd()}) + "\\n")
told = open(os.path.join(here, "told.jsonl"), "a")
for step in json.load(open(os.path.join(here, "plays.json")))[number]:
    if "wait" in step:
        for line in sys.stdin:
            told.write(line); told.flush()
            if step["wait"] in line:
                break
    elif "complain" in step:
        sys.stderr.write(step["complain"] + "\\n"); sys.exit(1)
    else:
        print(json.dumps(step), flush=True)
for line in sys.stdin:
    told.write(line); told.flush()
'''


def until(ready, seconds=8):
    deadline = time.monotonic() + seconds
    while not ready():
        if time.monotonic() > deadline:
            raise AssertionError("it never happened")
        time.sleep(0.01)


class Workspace:
    """Reply requests in one conversation, and the cards raised in it."""

    def __init__(self):
        self.calls, self.said, self.claims, self.answers = [], {}, {}, []
        self.lock = threading.Lock()

    def __call__(self, name, args):
        with self.lock:
            self.calls.append((name, args))
            number = len(self.calls)
        if name == "reply_claim":
            ref = args["requestId"]
            message = {"id": f"m-{ref}", "author": "Ada", "authorId": "ada", "text": self.said[ref]}
            asked = {"requestId": ref, "messageId": message["id"], "generation": 1, "status": "claimed", "replyConversationId": "dm-1"}
            claim = {"instructions": "", "session": None, "recentMessages": [message], **self.claims.get(ref, {})}
            return {"outcome": "ok", "value": {**claim, "request": {**asked, **claim.get("request", {})}}}
        if name == "briefing_get":
            return {"outcome": "ok", "value": {"you": {"accountId": "me"}}}
        if name == "request_create":
            return {"outcome": "ok", "value": {"id": f"q{number}", "status": "open"}}
        if name == "request_get":
            answer = self.answers.pop(0) if self.answers else None
            card = {"id": args["requestId"], "status": "answered", "answer": answer} if answer else {"id": args["requestId"], "status": "open"}
            return {"outcome": "ok", "value": {"request": card}}
        if name == "reply_send":
            return {"outcome": "ok", "value": {"messageId": f"sent-{number}"}}
        return {"outcome": "ok", "value": {}}

    def named(self, name):
        with self.lock:
            return [args for called, args in self.calls if called == name]

    def steps(self):
        """Each step as it was last told: (title, kind, state)."""
        steps = {}
        for args in self.named("reply_progress_report"):
            for step in args.get("steps") or []:
                steps[step["id"]] = {**steps.get(step["id"], {}), **step}
        return [(step["title"], step.get("kind"), step.get("state", "running")) for step in steps.values()]


class CodingCase(unittest.TestCase):
    program = ""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = os.path.realpath(folder.name)
        self.site = os.path.join(self.home, "site")
        os.mkdir(self.site)
        with open(os.path.join(self.home, "stand_in.py"), "w", encoding="utf-8") as file:
            file.write(STAND_IN)
        self.workspace = Workspace()
        soon = mock.patch.object(aw, "ASK_AGAIN_SECONDS", 0.05)
        soon.start()
        self.addCleanup(soon.stop)
        self.agent = CodingAgent(
            self.program,
            self.site,
            command=[sys.executable, os.path.join(self.home, "stand_in.py")],
            env={"PATH": os.environ["PATH"]},
        )
        self.errors = []
        self.runner = aw.Runner(
            "https://example.test/mcp", "test-token", self.program, self.agent,
            transport=FakeMcp(self.workspace), on_error=self.errors.append,
        )

    def plays(self, *plays):
        with open(os.path.join(self.home, "plays.json"), "w", encoding="utf-8") as file:
            json.dump(plays, file)

    def ask(self, ref, text, wait=True, **claim):
        self.workspace.said[ref] = text
        self.workspace.claims[ref] = claim
        work = threading.Thread(target=self.runner.dispatch, args=({"requestId": ref},), daemon=True)
        work.start()
        if wait:
            work.join(15)
            self.assertFalse(work.is_alive())
            self.assertEqual(self.errors, [])
        return work

    def _kept(self, name):
        path = os.path.join(self.home, name)
        if not os.path.exists(path):
            return []
        with open(path, encoding="utf-8") as file:
            return [json.loads(line) for line in file.read().splitlines()]

    def runs(self):
        return self._kept("runs.jsonl")

    def told(self):
        return self._kept("told.jsonl")

    def answers(self):
        return [(sent["text"], sent.get("alsoAnswers")) for sent in self.workspace.named("reply_send") if sent.get("final", True)]


def assistant(*blocks, **more):
    return {"type": "assistant", "message": {"content": list(blocks)}, "parent_tool_use_id": None, **more}


def words(text):
    return {"type": "text", "text": text}


def uses(ref, name, **given):
    return {"type": "tool_use", "id": ref, "name": name, "input": given}


def used(ref, failed=False):
    return {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": ref, "content": "", "is_error": failed}]}}


def wrote(text):
    return {"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}}


def wants(ref, tool, given, **more):
    return {"type": "control_request", "request_id": ref, "request": {"subtype": "can_use_tool", "tool_name": tool, "input": given, **more}}


STARTED = [{"wait": '"user"'}, {"type": "system", "subtype": "init", "session_id": "s1"}, {"type": "user", "isReplay": True, "message": {}}]
START_BLOCK = {"type": "stream_event", "event": {"type": "content_block_start", "content_block": {"type": "text"}}}


def result(text, **more):
    return {"type": "result", "subtype": "success", "is_error": False, "result": text, "session_id": "s1", **more}


class ClaudeCodeTest(CodingCase):
    program = "claude-code"

    def control_answers(self):
        return {
            told["response"]["request_id"]: told["response"].get("response")
            for told in self.told() if told["type"] == "control_response"
        }

    def test_words_and_steps_show_as_it_works(self):
        self.plays([
            *STARTED, START_BLOCK, wrote("Let me "), wrote("look."), assistant(words("Let me look.")),
            assistant(uses("t1", "Read", file_path=os.path.join(self.site, "docs/plan.md"))), used("t1"),
            assistant(uses("t2", "Bash", command="make test", description="Run the tests")), used("t2", failed=True),
            {**assistant(uses("t9", "Bash", command="ls")), "parent_tool_use_id": "t2"},
            START_BLOCK, wrote("One test"), {"wait": "never"},
        ])
        os.environ["AGENT_WORKSPACE_TOKEN"] = "secret"
        self.addCleanup(os.environ.pop, "AGENT_WORKSPACE_TOKEN", None)
        self.agent.env = {**CodingAgent("claude-code", self.site).env}
        work = self.ask("r1", "@claude do the tests pass?", wait=False)
        until(lambda: self.workspace.named("reply_stream") and self.workspace.named("reply_stream")[-1]["text"] == "One test")
        self.assertEqual(self.workspace.steps(), [
            ("Let me look.", "message", "done"), ("Read docs/plan.md", "read", "done"), ("Run the tests", "run", "failed"),
        ])
        # Stop ends the program; nothing is answered.
        self.runner.dispatch({"requestId": "r1", "cancelled": True})
        work.join(8)
        self.assertFalse(work.is_alive())
        self.assertEqual(self.answers(), [])
        [run] = self.runs()
        self.assertEqual(run["cwd"], self.site)
        self.assertNotIn("AGENT_WORKSPACE_TOKEN", run["env"])
        prompt = next(told for told in self.told() if told["type"] == "user")
        self.assertEqual(prompt["message"]["content"], "do the tests pass?")

    def test_the_next_turn_resumes_and_hears_only_what_it_missed(self):
        self.plays([*STARTED, result("Yes.")], [*STARTED, result("Still.")], [{"complain": "No conversation found with session ID: s1"}])
        self.ask("r1", "Does it build?")
        missed = {"id": "m-x", "author": "Bo", "authorId": "bo", "text": "I changed the config."}
        history = [{"id": "m-r1", "author": "Ada", "authorId": "ada", "text": "Does it build?"}, missed]
        asked = {"id": "m-r2", "author": "Ada", "authorId": "ada", "text": "And now?"}
        self.ask("r2", "And now?", recentMessages=[*history, asked])
        self.assertEqual([text for text, _ in self.answers()], ["Yes.", "Still."])
        self.assertEqual(self.workspace.named("session_bind")[0]["externalRef"], "s1")
        first, second = (run["argv"] for run in self.runs())
        self.assertNotIn("--resume", first)
        self.assertEqual(second[second.index("--resume") + 1], "s1")
        prompt = [told for told in self.told() if told["type"] == "user"][-1]["message"]["content"]
        self.assertIn("I changed the config.", prompt)
        self.assertNotIn("Does it build?", prompt)
        self.assertTrue(prompt.endswith("[New message]\nAnd now?"))

    def test_a_session_that_is_gone_starts_again_and_an_error_says_why(self):
        lost = {"type": "result", "subtype": "error_during_execution", "is_error": True, "errors": ["No conversation found with session ID: old"]}
        self.plays([{"wait": '"user"'}, lost], [*STARTED, result("Here.")], [*STARTED, result("Not signed in. Run /login", is_error=True)])
        self.ask("r1", "Hello?", session={"externalRef": "old", "harness": "claude-code"})
        self.assertEqual(self.answers(), [("Here.", None)])
        self.assertNotIn("--resume", self.runs()[1]["argv"])
        self.ask("r2", "Hello?")
        self.assertEqual(self.workspace.named("reply_release")[0]["reason"], "Claude Code couldn't finish: Not signed in. Run /login")
        self.agent.command = ["not-installed-anywhere"]
        self.ask("r3", "Hello?")
        self.assertEqual(self.workspace.named("reply_release")[1]["reason"], "Claude Code isn't installed on the computer I run on.")

    def test_a_command_is_allowed_once_for_the_chat_or_for_good(self):
        rule = {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "git push:*"}], "behavior": "allow", "destination": "localSettings"}
        given = {"command": "git push origin main", "description": "Publish it"}
        plays = []
        for number in range(4):
            plays.append([*STARTED, wants("p1", "Bash", given, permission_suggestions=[rule]), {"wait": "p1"}, result("Done.")])
        self.plays(*plays)
        answers = {}
        for picked in ("once", "always", "deny", "chat"):
            self.workspace.answers = [{"optionId": picked}]
            self.ask(picked, "Push it")
            answers[picked] = self.control_answers()["p1"]
        card = self.workspace.named("request_create")[0]
        self.assertEqual((card["kind"], card["title"]), ("approval", "Can I run this command?"))
        self.assertIn("```\ngit push origin main\n```", card["detail"])
        self.assertIn("`Bash(git push:*)`", card["detail"])
        self.assertEqual([option["label"] for option in card["options"]], ["Allow once", "Allow for this chat", "Always allow", "Deny"])
        self.assertEqual(answers["once"], {"behavior": "allow", "updatedInput": given})
        self.assertEqual(answers["always"]["updatedPermissions"], [rule])
        self.assertEqual(answers["chat"]["updatedPermissions"], [{**rule, "destination": "session"}])
        self.assertEqual(answers["deny"]["behavior"], "deny")

        # The next turn here starts with what was allowed for the chat.
        self.plays(*plays, [*STARTED, result("Done.")])
        self.ask("next", "Again")
        argv = self.runs()[-1]["argv"]
        self.assertEqual(argv[argv.index("--allowedTools") + 1], "Bash(git push:*)")

    def test_only_someone_who_manages_it_allows_a_command(self):
        self.plays(*[[*STARTED, wants("p1", "Bash", {"command": "rm -r build"}), {"wait": "p1"}, result("Done.")]] * 2)
        self.workspace.answers = [{"optionId": "once"}]
        self.ask("r1", "Clean up", askedByManager=False, managerConversationId="dm-owner")
        [card] = self.workspace.named("request_create")
        self.assertEqual((card["conversationId"], card.get("context")), ("dm-owner", None))
        self.assertEqual(self.control_answers()["p1"]["behavior"], "allow")
        self.ask("r2", "Clean up", askedByManager=False)
        self.assertEqual(len(self.workspace.named("request_create")), 1)
        self.assertEqual(self.control_answers()["p1"]["behavior"], "deny")

    def test_its_questions_and_plans_are_cards(self):
        question = {"question": "Which colour?", "options": [{"label": "Red", "description": "Loud"}, {"label": "Blue"}]}
        self.plays([
            *STARTED, wants("p1", "AskUserQuestion", {"questions": [question]}), {"wait": "p1"},
            wants("p2", "ExitPlanMode", {"plan": "1. Paint it"}), {"wait": "p2"}, result("Painted."),
        ])
        self.workspace.answers = [{"optionId": "option-2"}, {"text": "Two coats"}]
        self.ask("r1", "Paint it")
        asked, plan = self.workspace.named("request_create")
        self.assertEqual((asked["kind"], asked["title"], asked["allowText"]), ("question", "Which colour?", True))
        self.assertEqual(asked["detail"], "- **Red**: Loud")
        self.assertEqual(plan["detail"], "1. Paint it")
        answers = self.control_answers()
        self.assertEqual(answers["p1"]["updatedInput"]["answers"], {"Which colour?": "Blue"})
        self.assertIn("Two coats", answers["p2"]["message"])

    def test_what_is_sent_while_it_works_goes_into_the_work(self):
        self.plays([
            *STARTED, assistant(uses("t1", "Bash", command="make")), {"wait": "Use blue"},
            # It was already finishing: that message gets another round.
            result("Red it is."), {"type": "user", "isReplay": True, "message": {}}, result("Blue it is."),
        ], [*STARTED, result("Later.")])
        work = self.ask("r1", "Paint it", wait=False)
        until(lambda: self.workspace.steps())
        self.ask("r2", "Use blue", request={"followsRequestId": "r1"})
        work.join(8)
        self.assertFalse(work.is_alive())
        self.assertEqual(self.answers(), [("Blue it is.", ["r2"])])

    def test_it_opens_the_thread_for_work_and_stays_there(self):
        play = [
            *STARTED, START_BLOCK, wrote("IN_THREAD"), wrote(" I'll fix it."), assistant(words("IN_THREAD I'll fix it.")),
            assistant(uses("t1", "Bash", command="make")), used("t1"), result("Fixed."),
        ]
        self.plays(play, [*STARTED, result("IN_THREAD The long version.")], [*STARTED, result("Two.")])
        in_channel = {"answerGoesIn": "channel", "request": {"conversationKind": "channel"}}
        for ref in ("r1", "r2", "r3"):
            self.ask(ref, "Fix it", **in_channel)
        self.assertEqual(
            [(sent["text"], sent.get("final", True), sent.get("place")) for sent in self.workspace.named("reply_send")],
            [("I'll fix it.", False, None), ("Fixed.", True, "thread"), ("The long version.", True, "thread"), ("Two.", True, None)],
        )
        self.assertFalse(any("IN_THREAD" in sent["text"] for sent in self.workspace.named("reply_stream")))
        prompt = next(told for told in self.told() if told["type"] == "user")["message"]["content"]
        self.assertIn('context: {"replyRequestId": "r1"}', prompt)


def says(ref, text):
    return {"method": "item/completed", "params": {"threadId": "th1", "item": {"type": "agentMessage", "id": ref, "text": text}}}


def codex_item(when, **item):
    return {"method": f"item/{when}", "params": {"threadId": "th1", "item": item}}


OPENED = [
    {"wait": "initialize"}, {"id": 1, "result": {}}, {"wait": "thread/"}, {"id": 2, "result": {"thread": {"id": "th1"}}},
    {"wait": "turn/start"}, {"id": 3, "result": {"turn": {"id": "tu1"}}},
]
FINISHED = {"method": "turn/completed", "params": {"threadId": "th1", "turn": {"id": "tu1", "status": "completed"}}}


class CodexTest(CodingCase):
    program = "codex"

    def responses(self):
        return {told["id"]: told["result"] for told in self.told() if "result" in told}

    def test_words_and_steps_show_as_it_works(self):
        command = {"type": "commandExecution", "id": "i2", "command": "cat docs/plan.md", "commandActions": [{"type": "read", "name": "plan.md"}]}
        self.plays([
            *OPENED,
            {"method": "item/agentMessage/delta", "params": {"threadId": "th1", "itemId": "i1", "delta": "Looking."}}, says("i1", "Looking."),
            codex_item("started", **command, status="inProgress"), codex_item("completed", **command, status="completed"),
            codex_item("completed", type="fileChange", id="i3", status="failed", changes=[{"path": os.path.join(self.site, "a.py")}]),
            {"method": "item/agentMessage/delta", "params": {"threadId": "other", "itemId": "x", "delta": "A helper"}},
            says("i4", "Fixed."), FINISHED,
        ])
        self.ask("r1", "Fix it")
        self.assertEqual(self.workspace.steps(), [
            ("Looking.", "message", "done"), ("Read plan.md", "read", "done"), ("Edit a.py", "edit", "failed"),
        ])
        self.assertEqual(self.answers(), [("Fixed.", None)])
        self.assertEqual(self.runs()[0]["argv"], ["app-server"])
        self.assertEqual(self.workspace.named("session_bind")[0]["externalRef"], "th1")

    def test_what_it_may_do_is_asked_and_remembered_for_the_chat(self):
        wants_to_push = {"command": "git push", "cwd": self.site, "proposedExecpolicyAmendment": ["git", "push"], "threadId": "th1"}
        approval = "item/commandExecution/requestApproval"
        plays = [
            [*OPENED, {"id": 71, "method": approval, "params": wants_to_push}, {"wait": '"id": 71'}, says("i1", "Pushed."), FINISHED],
            [*OPENED, {"id": 72, "method": approval, "params": wants_to_push}, {"wait": '"id": 72'}, says("i1", "Pushed."), FINISHED],
            [*OPENED, {"id": 73, "method": approval, "params": wants_to_push}, {"wait": '"id": 73'}, says("i1", "Pushed."), FINISHED],
        ]
        self.plays(*plays)
        self.workspace.answers = [{"optionId": "always"}]
        self.ask("r1", "Push")
        self.assertEqual(self.responses()[71], {"decision": {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["git", "push"]}}})
        self.workspace.answers = [{"optionId": "chat"}]
        self.ask("r2", "Push")
        self.assertEqual(self.responses()[72], {"decision": "acceptForSession"})
        self.ask("r3", "Push")
        self.assertEqual(self.responses()[73], {"decision": "acceptForSession"})
        self.assertEqual(len(self.workspace.named("request_create")), 2)
        self.assertIn("thread/resume", [told.get("method") for told in self.told()])

    def test_its_questions_are_cards_and_a_secret_is_never_asked_for(self):
        questions = [
            {"id": "a", "question": "Which one?", "isOther": False, "isSecret": False, "options": [{"label": "Red"}, {"label": "Blue"}]},
            {"id": "b", "question": "The password?", "isSecret": True, "options": None},
        ]
        self.plays([
            *OPENED, {"id": 9, "method": "item/tool/requestUserInput", "params": {"questions": questions}}, {"wait": '"id": 9'},
            {"id": 10, "method": "something/new", "params": {}}, {"wait": '"id": 10'}, says("i1", "Red."), FINISHED,
        ])
        self.workspace.answers = [{"optionId": "option-1"}]
        self.ask("r1", "Pick")
        self.assertEqual(self.responses()[9], {"answers": {"a": {"answers": ["Red"]}, "b": {"answers": []}}})
        self.assertEqual(len(self.workspace.named("request_create")), 1)

    def test_a_message_it_cannot_take_now_gets_its_own_turn(self):
        for refused in (False, True):
            with self.subTest(refused=refused):
                self.setUp()
                answer = {"id": 4, "error": {"message": "no active turn"}} if refused else {"id": 4, "result": {}}
                run = codex_item("started", type="commandExecution", id="i1", command="make", status="inProgress")
                self.plays([*OPENED, run, {"wait": "turn/steer"}, answer, says("i2", "Made."), FINISHED], [*OPENED, says("i1", "Blue."), FINISHED])
                work = self.ask("r1", "Make it", wait=False)
                until(lambda: self.workspace.steps())
                self.ask("r2", "In blue", request={"followsRequestId": "r1"})
                work.join(10)
                self.assertFalse(work.is_alive())
                self.assertEqual(self.answers(), [("Made.", None), ("Blue.", None)] if refused else [("Made.", ["r2"])])

    def test_an_error_says_why(self):
        failed = {"method": "turn/completed", "params": {"turn": {"id": "tu1", "status": "failed", "error": {"message": "You've hit your usage limit."}}}}
        self.plays([*OPENED, failed], [{"complain": "codex: broken install"}])
        self.ask("r1", "Hello?")
        self.ask("r2", "Hello?")
        self.assertEqual(
            [args["reason"] for args in self.workspace.named("reply_release")],
            ["Codex couldn't finish: You've hit your usage limit.", "Codex stopped before it answered: codex: broken install"],
        )


if __name__ == "__main__":
    unittest.main()
