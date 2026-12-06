"""A stand-in for `codex exec --json` in tests: it reads the message on stdin
(`-`), logs how it was called (to $FAKE_AGENT_LOG), and prints JSON Lines
shaped like Codex's (`codex exec resume <id>` keeps the thread id). FAIL in
the message makes the turn fail. With --sandbox workspace-write, a line
`WRITE PATH TEXT` writes TEXT (and " (codex)") to PATH in its folder."""

import json
import os
import sys
import time

def append_log(path, record):
    """Append one JSON line to the shared log, under a lock file: fake agents
    can run at once, and Windows doesn't make two processes' appends to one
    file atomic."""
    lock = path + ".lock"
    fd = None
    for _ in range(1000):
        try:
            fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            break
        except (FileExistsError, PermissionError):  # Windows: a lock being removed
            time.sleep(0.01)
    try:
        with open(path, "a", encoding="utf-8") as f:
            f.write(json.dumps(record) + "\n")
    finally:
        if fd is not None:
            os.close(fd)
            os.remove(lock)


args = sys.argv[1:]
# UTF-8, as Lexi sends it (Windows would decode it in its code page).
message = sys.stdin.buffer.read().decode("utf-8") if args and args[-1] == "-" else ""
log = os.environ.get("FAKE_AGENT_LOG")
if log:
    append_log(log, {
        "agent": "codex",
        "argv": args,
        "cwd": os.getcwd(),
        "stdin": message,
        "keys": [k for k in ("CODEX_API_KEY", "OPENAI_API_KEY") if k in os.environ],
    "codex_key_value": os.environ.get("CODEX_API_KEY"),
    })

thread = args[args.index("resume") + 1] if "resume" in args else "thr-1"
last = message.strip().splitlines()[-1] if message.strip() else ""


def out(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


out({"type": "thread.started", "thread_id": thread})
out({"type": "turn.started"})
out({"type": "item.started", "item": {"id": "item_1", "type": "command_execution", "command": "bash -lc ls", "status": "in_progress"}})
out({"type": "item.completed", "item": {"id": "item_1", "type": "command_execution", "command": "bash -lc ls", "exit_code": 0, "status": "completed"}})
if "--sandbox" in args and args[args.index("--sandbox") + 1] == "workspace-write":
    for i, line in enumerate(message.splitlines()):
        if line.startswith("WRITE "):
            _, name, text = line.split(" ", 2)
            os.makedirs(os.path.dirname(os.path.join(os.getcwd(), name)), exist_ok=True)
            with open(os.path.join(os.getcwd(), name), "w", encoding="utf-8", newline="\n") as f:
                f.write(text + " (codex)\n")
            out({"type": "item.completed", "item": {"id": f"w{i}", "type": "file_change",
                 "changes": [{"path": os.path.join(os.getcwd(), name), "kind": "add"}], "status": "completed"}})
if "FAIL" in message:
    out({"type": "turn.failed", "error": {"message": "You've hit your usage limit."}})
    sys.exit(1)
out({"type": "item.completed", "item": {"id": "item_2", "type": "agent_message", "text": "Looking at the files."}})
out({"type": "item.completed", "item": {"id": "item_3", "type": "agent_message", "text": "Codex: " + last}})
out({"type": "turn.completed", "usage": {"input_tokens": 300, "cached_input_tokens": 100, "output_tokens": 40, "reasoning_output_tokens": 10}})
