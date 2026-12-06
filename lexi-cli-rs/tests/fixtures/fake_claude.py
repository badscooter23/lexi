"""A stand-in for `claude -p --output-format stream-json` in tests: it reads
the message on stdin, logs how it was called (to $FAKE_AGENT_LOG), and
prints JSON Lines shaped like Claude Code's. Words in the message pick a
behaviour: CRASH (stderr, exit 2), HANG (sleep), FAIL (an error result),
DENY (a denied action). A triage ("Size this change") answers with a
verdict: compete for BIG, solo_review for MEDIUM, else solo; a design is
needed for DESIGN. With --permission-mode acceptEdits (write access),
a line `WRITE PATH TEXT` writes TEXT (and " (claude)") to PATH in its folder,
and a line `COMMIT MESSAGE` commits everything there (as an agent may). Like
Claude Code, it won't write inside a `.git` folder (a sensitive place, which
needs a person's approval): such a write is denied and listed."""

import json
import os
import subprocess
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


def opt(name):
    return args[args.index(name) + 1] if name in args else None


# UTF-8, as Lexi sends it (Windows would decode it in its code page).
message = sys.stdin.buffer.read().decode("utf-8")
cwd = os.getcwd()
log = os.environ.get("FAKE_AGENT_LOG")
if log:
    append_log(log, {
        "argv": args,
        "cwd": cwd,
        "stdin": message,
        "anthropic_key": "ANTHROPIC_API_KEY" in os.environ,
    "anthropic_key_value": os.environ.get("ANTHROPIC_API_KEY"),
    })

if "CRASH" in message:
    sys.stderr.write("boom: not signed in\n")
    sys.exit(2)
if "HANG" in message:
    time.sleep(30)

resume = opt("--resume")
sid = resume or "sess-1"
cost = 0.25 if resume else 0.10
last = message.strip().splitlines()[-1] if message.strip() else ""


def out(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


out({"type": "system", "subtype": "init", "session_id": sid, "model": "claude-fake",
     "cwd": cwd, "tools": ["Read", "Bash"], "permissionMode": opt("--permission-mode")})
out({"type": "assistant", "message": {"content": [
    {"type": "text", "text": "Let me look."},
    {"type": "tool_use", "id": "t1", "name": "Read",
     "input": {"file_path": os.path.join(cwd, "README.md")}},
]}})
out({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "hi"}]}})
out({"type": "assistant", "message": {"content": [
    {"type": "tool_use", "id": "t2", "name": "Bash", "input": {"command": "ls -la\nmore"}},
]}})
denied = [{"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}}] if "DENY" in message else []
in_git = ".git" in cwd.replace("\\", "/").split("/")
if opt("--permission-mode") == "acceptEdits":
    for i, line in enumerate(message.splitlines()):
        if line.startswith("WRITE ") and in_git:
            _, name, text = line.split(" ", 2)
            denied.append({"tool_name": "Write", "tool_use_id": f"w{i}",
                           "tool_input": {"file_path": os.path.join(cwd, name), "content": text}})
        elif line.startswith("WRITE "):
            _, name, text = line.split(" ", 2)
            os.makedirs(os.path.dirname(os.path.join(cwd, name)) or cwd, exist_ok=True)
            with open(os.path.join(cwd, name), "w", encoding="utf-8", newline="\n") as f:
                f.write(text + " (claude)\n")
            out({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": f"w{i}", "name": "Write",
                 "input": {"file_path": os.path.join(cwd, name), "content": text}},
            ]}})
        elif line.startswith("COMMIT "):
            subprocess.run(["git", "add", "-A"], cwd=cwd, check=True)
            subprocess.run(["git", "-c", "user.name=Agent", "-c", "user.email=agent@example.com",
                            "-c", "commit.gpgsign=false", "commit", "-q", "-m", line[7:]],
                           cwd=cwd, check=True)
if "Size this change" in message:
    # A triage: the verdict a word in the goal asks for (BIG: compete,
    # MEDIUM: solo + review, else solo), as JSON at the end of the answer.
    shape = "compete" if "BIG" in message else "solo_review" if "MEDIUM" in message else "solo"
    design = "needed" if "DESIGN" in message else "optional"
    last = 'I looked. {"shape": "%s", "design": "%s", "reasons": "It touches the parser and its callers.", "areas": ["src/parse.rs"], "risks": ["old files"], "files": 4, "open": "medium"}' % (shape, design)
for piece in ["Answer: ", last]:
    out({"type": "stream_event", "event": {"type": "content_block_delta",
         "delta": {"type": "text_delta", "text": piece}}})
if "FAIL" in message:
    out({"type": "result", "subtype": "error_max_turns", "is_error": True,
         "errors": ["Reached the maximum number of turns"], "session_id": sid,
         "num_turns": 9, "total_cost_usd": cost, "permission_denials": denied})
else:
    out({"type": "result", "subtype": "success", "is_error": False,
         "result": "Answer: " + last, "session_id": sid, "num_turns": 3,
         "duration_ms": 1200, "total_cost_usd": cost,
         "usage": {"input_tokens": 100, "output_tokens": 20},
         "permission_denials": denied})
