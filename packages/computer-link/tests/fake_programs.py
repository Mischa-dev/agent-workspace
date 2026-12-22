"""Stand-ins for the programs, speaking their protocols on standard input and
output. Run as ``python fake_programs.py <which> …``."""

import json
import sys


def say(message):
    print(json.dumps(message), flush=True)


def hear():
    line = sys.stdin.readline()
    return json.loads(line) if line else None


def claude(arguments):
    if "--resume" in arguments and arguments[arguments.index("--resume") + 1] == "forgotten":
        hear()
        print("No conversation found with session ID", file=sys.stderr)
        sys.exit(1)
    turn = 0
    while True:
        message = hear()
        if message is None:
            return
        if message["type"] != "user":
            continue
        turn += 1
        text = message["message"]["content"][0]["text"]
        say({"type": "system", "subtype": "init"})
        say({"type": "stream_event", "event": {"type": "message_start"}})
        for part in ("Look", "ing"):
            say({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": part}}})
        if "wait for me" in text:
            while True:
                control = hear()
                if control and control["type"] == "control_request" and control["request"]["subtype"] == "interrupt":
                    say({"type": "result", "subtype": "error_during_execution", "is_error": True})
                    break
            continue
        if "run it" in text:
            use = {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "make", "description": "Build it"}}
            say({"type": "assistant", "message": {"content": [use]}})
            say(
                {
                    "type": "control_request",
                    "request_id": "r1",
                    "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": use["input"]},
                }
            )
            answer = hear()["response"]
            allowed = answer["response"]["behavior"] == "allow"
            say({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "is_error": not allowed, "content": "ok"}]}})
            say({"type": "result", "subtype": "success", "result": "Ran it" if allowed else "Not allowed"})
            continue
        if "sign out" in text:
            say({"type": "result", "subtype": "success", "is_error": True, "result": "Invalid API key · Please run /login"})
            continue
        say({"type": "assistant", "message": {"content": [{"type": "text", "text": f"Turn {turn}"}]}})
        say({"type": "result", "subtype": "success", "result": f"Turn {turn}: {text.splitlines()[-1]}"})


def codex(_arguments):
    turn = 0
    while True:
        message = hear()
        if message is None:
            return
        method, wanted = message.get("method"), message.get("id")
        if method == "initialize":
            say({"id": wanted, "result": {}})
        elif method == "thread/start":
            say({"id": wanted, "result": {"thread": {"id": "th-1"}}})
        elif method == "thread/resume":
            if message["params"]["threadId"] == "forgotten":
                say({"id": wanted, "error": {"code": -32600, "message": "no rollout found"}})
            else:
                say({"id": wanted, "result": {"thread": {"id": message["params"]["threadId"]}}})
        elif method == "model/list":
            say({"id": wanted, "result": {"data": [{"id": "big", "displayName": "Big"}, {"id": "old", "hidden": True}]}})
        elif method == "turn/start":
            turn += 1
            here = {"threadId": message["params"]["threadId"], "turnId": f"turn-{turn}"}
            say({"id": wanted, "result": {"turn": {"id": here["turnId"]}}})
            text = message["params"]["input"][0]["text"]
            if "wait for me" in text:
                while (hear() or {}).get("method") != "turn/interrupt":
                    pass
                say({"method": "turn/completed", "params": {**here, "turn": {"id": here["turnId"], "status": "interrupted"}}})
                continue
            say({"method": "item/agentMessage/delta", "params": {**here, "itemId": "m0", "delta": "Looking"}})
            answer = "Done"
            if "run it" in text:
                item = {"type": "commandExecution", "id": "c1", "command": "make", "status": "inProgress"}
                say({"method": "item/started", "params": {**here, "item": item}})
                say({"id": 900, "method": "item/commandExecution/requestApproval", "params": {**here, "itemId": "c1", "command": "make"}})
                decision = hear()["result"]["decision"]
                say({"method": "item/completed", "params": {**here, "item": {**item, "status": "completed" if decision == "accept" else "declined"}}})
                answer = decision
            say({"method": "item/completed", "params": {**here, "item": {"type": "agentMessage", "id": "m1", "text": answer}}})
            say({"method": "turn/completed", "params": {**here, "turn": {"id": here["turnId"], "status": "completed"}}})


def acp(_arguments):
    while True:
        message = hear()
        if message is None:
            return
        method, wanted = message.get("method"), message.get("id")
        if method == "initialize":
            say({"jsonrpc": "2.0", "id": wanted, "result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}})
        elif method == "session/new":
            say({"jsonrpc": "2.0", "id": wanted, "result": {"sessionId": "s-1"}})
        elif method == "session/load":
            say({"jsonrpc": "2.0", "id": wanted, "result": {}})
        elif method == "session/prompt":
            session = message["params"]["sessionId"]

            def update(**value):
                say({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": value}})

            text = message["params"]["prompt"][0]["text"]
            update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "Let me look."})
            update(sessionUpdate="tool_call", toolCallId="k1", title="Edit notes.md", kind="edit", status="pending")
            if "run it" in text:
                options = [{"optionId": "y", "kind": "allow_once", "name": "Yes"}, {"optionId": "n", "kind": "reject_once", "name": "No"}]
                say(
                    {
                        "jsonrpc": "2.0",
                        "id": 77,
                        "method": "session/request_permission",
                        "params": {"sessionId": session, "toolCall": {"toolCallId": "k1"}, "options": options},
                    }
                )
                picked = hear()["result"]["outcome"]["optionId"]
            else:
                picked = "none"
            update(sessionUpdate="tool_call_update", toolCallId="k1", status="completed")
            update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": f"Picked {picked}."})
            say({"jsonrpc": "2.0", "id": wanted, "result": {"stopReason": "end_turn"}})


if __name__ == "__main__":
    {"claude": claude, "codex": codex, "acp": acp}[sys.argv[1]](sys.argv[2:])
