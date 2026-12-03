"""A stand-in for an ACP agent (`claude-agent-acp`, `gemini --acp`) in tests:
JSON-RPC 2.0 over stdin/stdout, a message per line, as the Agent Client
Protocol v1 has it. It logs each run (to $FAKE_AGENT_LOG) and, per line of
the prompt:

  WRITE NAME TEXT   asks permission to edit NAME in its folder; if allowed,
                    writes it (through fs/write_text_file when offered)
  OUTSIDE           asks permission to edit a file outside its folder
  RUN COMMAND       asks permission to run a command
  READFS NAME       reads NAME through fs/read_text_file
  FSWRITE NAME TEXT writes NAME through fs/write_text_file, unasked
  REFUSE            ends the turn with stopReason refusal
  CRASH             exits at once with an error on stderr

$FAKE_ACP_CAPS picks how it goes on with a session: load (default: it
replays history), resume, or none. $FAKE_ACP_AUTH makes session/new ask for
sign-in."""

import json
import os
import sys
import time


def append_log(path, record):
    """Append one JSON line to the shared log, under a lock file."""
    lock = path + ".lock"
    fd = None
    for _ in range(1000):
        try:
            fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            break
        except (FileExistsError, PermissionError):
            time.sleep(0.01)
    try:
        with open(path, "a", encoding="utf-8") as f:
            f.write(json.dumps(record) + "\n")
    finally:
        if fd is not None:
            os.close(fd)
            os.remove(lock)


stdin = sys.stdin.buffer
caps_mode = os.environ.get("FAKE_ACP_CAPS", "load")
cwd = os.getcwd()
log = {
    "agent": "acp",
    "argv": sys.argv[1:],
    "cwd": cwd,
    "anthropic_key_value": os.environ.get("ANTHROPIC_API_KEY"),
    "methods": [],
    "modes": [],
    "options": [],
    "permissions": [],
    "fs": [],
}
client_caps = {}
next_id = [0]


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def read():
    line = stdin.readline()
    if not line:
        return None
    return json.loads(line.decode("utf-8"))


def notify(session, update):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}})


def ask(method, params):
    """A request to the client; its answer (result or error)."""
    next_id[0] += 1
    rid = "a%d" % next_id[0]
    send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
    while True:
        msg = read()
        if msg is None:
            sys.exit(0)
        if msg.get("id") == rid and "method" not in msg:
            return msg


def permission(session, call):
    r = ask("session/request_permission", {
        "sessionId": session,
        "toolCall": call,
        "options": [
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ],
    })
    outcome = r.get("result", {}).get("outcome", {})
    chosen = outcome.get("optionId") if outcome.get("outcome") == "selected" else "cancelled"
    log["permissions"].append({"kind": call.get("kind"), "outcome": chosen})
    return chosen == "allow"


def prompt(session, text, resumed):
    if "CRASH" in text:
        sys.stderr.write("boom: the adapter crashed\n")
        sys.exit(2)
    notify(session, {"sessionUpdate": "agent_message_chunk", "messageId": "m1",
                     "content": {"type": "text", "text": "Let me look."}})
    notify(session, {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "read",
                     "title": "Read %s/README.md" % cwd, "status": "pending",
                     "locations": [{"path": os.path.join(cwd, "README.md")}]})
    notify(session, {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed"})
    extra = ""
    for i, line in enumerate(text.splitlines()):
        tid = "w%d" % i
        if line.startswith("WRITE "):
            _, name, body = line.split(" ", 2)
            path = os.path.join(cwd, name)
            call = {"toolCallId": tid, "kind": "edit", "title": "Write " + name, "locations": [{"path": path}]}
            notify(session, dict(call, sessionUpdate="tool_call", status="pending"))
            if permission(session, call):
                if client_caps.get("fs", {}).get("writeTextFile"):
                    r = ask("fs/write_text_file", {"sessionId": session, "path": path, "content": body + " (acp)\n"})
                    log["fs"].append({"write": name, "ok": "result" in r})
                else:
                    with open(path, "w", encoding="utf-8", newline="\n") as f:
                        f.write(body + " (acp)\n")
                notify(session, {"sessionUpdate": "tool_call_update", "toolCallId": tid, "status": "completed"})
            else:
                notify(session, {"sessionUpdate": "tool_call_update", "toolCallId": tid, "status": "failed"})
        elif line.startswith("OUTSIDE"):
            outside = os.path.join(os.path.dirname(cwd.rstrip("/\\")), "elsewhere.txt")
            call = {"toolCallId": tid, "kind": "edit", "title": "Write elsewhere.txt", "locations": [{"path": outside}]}
            notify(session, dict(call, sessionUpdate="tool_call", status="pending"))
            permission(session, call)
        elif line.startswith("RUN "):
            call = {"toolCallId": tid, "kind": "execute", "title": "Run " + line[4:]}
            notify(session, dict(call, sessionUpdate="tool_call", status="pending"))
            permission(session, call)
        elif line.startswith("READFS "):
            r = ask("fs/read_text_file", {"sessionId": session, "path": os.path.join(cwd, line[7:].strip())})
            got = r.get("result", {}).get("content", "")
            log["fs"].append({"read": line[7:].strip(), "ok": "result" in r})
            extra = " (read: %s)" % got.splitlines()[0] if got else ""
        elif line.startswith("FSWRITE "):
            _, name, body = line.split(" ", 2)
            r = ask("fs/write_text_file", {"sessionId": session, "path": os.path.join(cwd, name), "content": body})
            log["fs"].append({"write": name, "ok": "result" in r})
    notify(session, {"sessionUpdate": "usage_update", "used": 1000, "size": 200000,
                     "cost": {"amount": 0.12 if resumed else 0.05, "currency": "USD"}})
    last = text.strip().splitlines()[-1] if text.strip() else ""
    notify(session, {"sessionUpdate": "agent_message_chunk", "messageId": "m2",
                     "content": {"type": "text", "text": "Answer: " + last + extra}})
    return "refusal" if "REFUSE" in text else "end_turn"


session = None
resumed = False
while True:
    msg = read()
    if msg is None:
        break
    method, mid, p = msg.get("method"), msg.get("id"), msg.get("params") or {}
    if method is None:
        continue
    log["methods"].append(method)
    if method == "initialize":
        client_caps = p.get("clientCapabilities", {})
        log["client_caps"] = client_caps
        caps = {"loadSession": caps_mode == "load", "promptCapabilities": {}, "sessionCapabilities": {}}
        if caps_mode == "resume":
            caps["sessionCapabilities"]["resume"] = {}
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1, "agentCapabilities": caps, "authMethods": []}})
    elif method == "session/new":
        if os.environ.get("FAKE_ACP_AUTH"):
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": "Authentication required"}})
            continue
        session = "acp-1"
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "sessionId": session,
            "modes": {"currentModeId": "default", "availableModes": [
                {"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"},
                {"id": "acceptEdits", "name": "Accept edits"}]},
            "configOptions": [{"id": "model", "name": "Model", "category": "model", "type": "select",
                               "currentValue": "default",
                               "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}]}],
        }})
    elif method in ("session/load", "session/resume"):
        session, resumed = p.get("sessionId"), True
        log["resumed"] = session
        if method == "session/load":
            notify(session, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "earlier question"}})
            notify(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "earlier answer"}})
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "configOptions": [{"id": "model", "category": "model", "type": "select", "currentValue": "default",
                               "options": [{"value": "default"}, {"value": "opus"}]}],
            "modes": {"currentModeId": "default", "availableModes": [{"id": "plan"}, {"id": "acceptEdits"}]},
        }})
    elif method == "session/set_mode":
        log["modes"].append(p.get("modeId"))
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif method == "session/set_config_option":
        log["options"].append({p.get("configId"): p.get("value")})
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": []}})
    elif method == "session/prompt":
        text = "".join(b.get("text", "") for b in p.get("prompt", []) if b.get("type") == "text")
        log["prompt"] = text
        stop = prompt(p.get("sessionId"), text, resumed)
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": stop}})
        if os.environ.get("FAKE_AGENT_LOG"):
            append_log(os.environ["FAKE_AGENT_LOG"], log)
    elif mid is not None:
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "unknown " + method}})
