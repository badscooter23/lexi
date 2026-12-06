"""The runtime bindings (lexi-host from Python) against a local mock provider.

Each test gets its own ``$LEXI_HOME`` whose providers point at an in-process
HTTP server, so nothing reaches a real provider.
"""

import base64
import json

import pytest

import lexi
from conftest import ok


RESPONSE = {
    "model": "m",
    "status": "completed",
    "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2},
    "output": [
        {
            "type": "message",
            "content": [
                {
                    "type": "output_text",
                    "text": "Answer.",
                    "annotations": [
                        {"type": "url_citation", "url": "https://a.example", "title": "A"}
                    ],
                }
            ],
        }
    ],
}

SSE = (
    "event: response.web_search_call.searching\ndata: {}\n\n"
    'event: response.output_text.delta\ndata: {"delta":"Ans"}\n\n'
    'event: response.output_text.delta\ndata: {"delta":"wer."}\n\n'
    "event: response.completed\ndata: "
    + json.dumps({"type": "response.completed", "response": RESPONSE})
    + "\n\n"
)


def test_respond_and_stream_pass_key_options_messages_and_system(mock):
    # Each keyword reaches its own place (they were once passed in the wrong
    # order: key= became the options, options= the messages).
    cfg = mock.home / "providers" / "providers-config.yaml"
    cfg.write_text(cfg.read_text().replace(
        "    api: responses\n    api_key: k\n    default_model: m\n",
        "    api: responses\n    api_key: k\n    default_model: m\n    keys:\n      work:\n        api_key: kw\n",
        1,
    ))
    thread = [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}]
    kw = dict(key="work", options={"max_output_tokens": 50}, messages=thread, system="Be brief.")

    mock.routes[("POST", "/responses")] = ok(RESPONSE)
    r = lexi.respond("p", "And now?", **kw)
    assert r["text"] == "Answer."

    mock.routes[("POST", "/responses")] = lambda _b: (200, "text/event-stream", SSE.encode())
    events = list(lexi.stream("p", "And now?", **kw))
    assert "".join(e.get("text", "") for e in events if e["event"] == "delta") == "Answer."

    for body, auth in zip(mock.bodies(), mock.auth):
        assert auth == "Bearer kw"
        assert body["max_output_tokens"] == 50
        assert body["instructions"] == "Be brief."
        assert [m["role"] for m in body["input"]] == ["user", "assistant", "user"]
    assert len(mock.bodies()) == 2


def test_respond_returns_the_cli_json_shape(mock):
    mock.routes[("POST", "/responses")] = ok(RESPONSE)
    r = lexi.respond("p", "hi")
    assert r["provider"] == "p"
    assert r["model"] == "m"
    assert r["text"] == "Answer."
    assert r["metadata"]["total_tokens"] == 2
    assert "sources" not in r and "raw" not in r
    body = mock.bodies()[0]
    assert body["model"] == "m"
    assert "hi" in json.dumps(body["input"])

    r = lexi.respond("p", "hi", cite=True, raw=True)
    assert r["sources"] == ["[1] https://a.example — A"]
    assert r["raw"]["status"] == "completed"


def test_saved_prompts_role_and_body_options(mock):
    mock.routes[("POST", "/responses")] = ok(RESPONSE)
    prompts = mock.home / "prompts"
    prompts.mkdir()
    (prompts / "greet.json").write_text(json.dumps({"prompt": "hello there", "role": "user"}))
    (prompts / "$$.json").write_text(json.dumps({"prompt": "the active one"}))

    lexi.respond("p", prompt="greet")
    lexi.respond("p")
    lexi.respond(
        "p",
        "x",
        params={"max_output_tokens": 50},
        set={"temperature": 0.25},
        unset=["max_output_tokens"],
    )
    first, active, opts = mock.bodies()
    assert "hello there" in json.dumps(first["input"])
    assert "the active one" in json.dumps(active["input"])
    assert opts["temperature"] == 0.25
    assert "max_output_tokens" not in opts  # unset beats params

    with pytest.raises(lexi.LexiError, match='prompt "nope" not found'):
        lexi.respond("p", prompt="nope")
    with pytest.raises(ValueError, match="not both"):
        lexi.respond("p", "x", prompt="greet")


def test_common_options_go_to_the_apis_field(mock):
    # p speaks the Responses API: max_output_tokens there, instructions for system.
    out = lexi.prepare("p", "hi", options={"max_output_tokens": 50, "system": "Be brief.", "seed": 1})
    assert out["body"]["max_output_tokens"] == 50
    assert out["body"]["instructions"] == "Be brief."
    assert "seed" not in out["body"]  # Responses has no seed: ignored
    shown = lexi.options.show("p")
    assert shown["api"] == "responses"
    assert next(o for o in shown["options"] if o["name"] == "seed")["sent_as"] is None
    alone = lexi.options.show(api="messages")
    assert alone["api"] == "messages" and "provider" not in alone
    assert next(o for o in alone["options"] if o["name"] == "max_output_tokens")["default"] == 4096
    with pytest.raises(ValueError):
        lexi.options.show("p", api="messages")


def test_a_conversation_goes_in_the_apis_shape(mock):
    out = lexi.prepare(
        "p", "And now?",
        messages=[{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}],
        system="Be brief.",
    )
    body = out["body"]
    assert body["instructions"] == "Be brief."
    assert [m["role"] for m in body["input"]] == ["user", "assistant", "user"]
    assert body["input"][1]["content"] == [{"type": "output_text", "text": "Hello!"}]
    assert body["input"][2]["content"] == [{"type": "input_text", "text": "And now?"}]
    with pytest.raises(lexi.LexiError, match="ends with a user message"):
        lexi.prepare("p", messages=[{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "A"}])
    assert mock.requests == []


def test_a_session_sends_each_turn_and_keeps_the_thread(mock):
    # Sessions stream (to time the first token).
    mock.routes[("POST", "/responses")] = lambda _b: (200, "text/event-stream", SSE.encode())
    s = lexi.sessions.new(["p"], system="Be brief.")
    assert s["participants"][0]["id"] == "p1"
    turn = lexi.sessions.send("Hi")
    assert turn["n"] == 1
    r = turn["replies"][0]
    assert r["status"] == "done" and r["text"] == "Answer."
    assert "total_ms" in r["stats"] and "first_token_ms" in r["stats"]
    assert r["stats"]["output_tokens"] == 1
    lexi.sessions.send("And now?")
    second = mock.bodies()[-1]
    assert second["instructions"] == "Be brief."
    assert [m["role"] for m in second["input"]] == ["user", "assistant", "user"]
    assert lexi.sessions.list()[0]["turns"] == 2
    s = lexi.sessions.update(title="Renamed", settings={"p1": {"temperature": 0.3}})
    assert s["title"] == "Renamed" and s["participants"][0]["settings"] == {"temperature": 0.3}
    with pytest.raises(lexi.LexiError, match="pick a judge first"):
        lexi.sessions.judge()
    s = lexi.sessions.update(tools=["web_search"], participant_tools={"p1": []})
    assert s["tools"] == ["web_search"] and s["participants"][0]["tools"] == []
    s = lexi.sessions.update(judge="p", auto_judge=True, keep="carried")
    assert s["judge"]["label"] == "p" and s["auto_judge"] is True and s["keep"] == "carried"
    with pytest.raises(lexi.LexiError, match="at least two"):
        lexi.sessions.judge(1)
    lexi.sessions.carry(1, "p1")
    assert lexi.sessions.get()["turns"][0]["carried"] == {"participant": "p1"}
    # Near the limit: the estimate, compress, prune, a new session.
    u = lexi.sessions.usage(message="Next")
    assert u["participants"][0]["participant"] == "p1" and u["near"] is False
    assert u["unknown"] == ["p"]  # its window isn't known
    s = lexi.sessions.compress(1)
    assert s["summary"]["through"] == 1 and s["summary"]["text"] == "Answer."
    s = lexi.sessions.prune(2)
    assert s["pruned"] == 2
    s = lexi.sessions.prune(0)
    assert "pruned" not in s
    s = lexi.sessions.compress(clear=True)
    assert "summary" not in s
    n = lexi.sessions.new_from(s["id"])
    assert n["id"] != s["id"] and n["summary"]["from"] == s["id"]
    # Pinning, sizes and deleting several.
    p = lexi.sessions.pin(s["id"])
    assert p["pinned"] is True
    listed = {x["id"]: x for x in lexi.sessions.list()}
    assert listed[s["id"]]["pinned"] is True and listed[s["id"]]["size"] > 0
    assert lexi.sessions.list()[0]["id"] == n["id"]  # pinning didn't move it up
    sp = lexi.sessions.limits()
    assert sp["count"] == 2 and sp["pinned"] == 1 and sp["unpinned"] == 1
    assert sp["keep"] == 100 and sp["max_size"] == 1_000_000_000 and sp["near"] is False
    assert sp["keep_percent"] == 1.0 and 0 < sp["size_percent"] < 0.01
    sp = lexi.sessions.limits(keep=2, max_size="2 GB", keep_threshold=50)
    assert sp["keep"] == 2 and sp["max_size"] == 2_000_000_000 and sp["near_keep"] is True
    with pytest.raises(lexi.LexiError, match="sessions_size_threshold"):
        lexi.sessions.limits(size_threshold=0)
    lexi.sessions.limits(keep=100, max_size="1 GB", keep_threshold=80)
    r = lexi.sessions.remove(older_than="2000-01-01", dry_run=True)
    assert r["removed"] == [] and r["dry_run"] is True
    with pytest.raises(ValueError):
        lexi.sessions.remove()
    r = lexi.sessions.remove(n["id"], s["id"])
    assert sorted(r["removed"]) == sorted([n["id"], s["id"]]) and r["freed"] > 0
    assert lexi.sessions.list() == []


def test_prepare_composes_without_sending(mock):
    out = lexi.prepare("p", "hi", set=[("temperature", 0.5)], mode="stream")
    assert out["provider"] == "p" and out["model"] == "m"
    assert out["body"]["stream"] is True
    assert out["body"]["temperature"] == 0.5
    assert mock.requests == []


def test_stream_yields_the_ndjson_events(mock):
    mock.routes[("POST", "/responses")] = lambda _b: (200, "text/event-stream", SSE.encode())
    events = list(lexi.stream("p", "hi", cite=True))
    kinds = [e["event"] for e in events]
    assert kinds[0] == "provider_start"
    assert kinds[-1] == "provider_done"
    assert "activity" in kinds
    assert "".join(e["text"] for e in events if e["event"] == "delta") == "Answer."
    done = events[-1]
    assert done["text"] == "Answer."
    assert done["model"] == "m"
    assert done["sources"] == ["[1] https://a.example — A"]
    assert mock.bodies()[0]["stream"] is True


def test_stream_failure_raises(mock):
    mock.routes[("POST", "/responses")] = lambda _b: (500, "application/json", b'{"error":"boom"}')
    it = lexi.stream("p", "hi")
    assert next(it)["event"] == "provider_start"
    with pytest.raises(lexi.LexiError, match="500"):
        next(it)
    with pytest.raises(StopIteration):
        next(it)


def _job_routes(mock):
    polls = {"n": 0}

    def poll(_b):
        polls["n"] += 1
        body = {"id": "resp_1", "status": "in_progress"} if polls["n"] == 1 else dict(RESPONSE, id="resp_1")
        return 200, "application/json", json.dumps(body).encode()

    mock.routes[("POST", "/responses")] = ok({"id": "resp_1", "status": "queued"})
    mock.routes[("GET", "/responses/resp_1")] = poll


def test_submit_then_status_then_wait(mock):
    _job_routes(mock)
    job = lexi.submit("p", "go")
    assert job["id"] == "resp_1"
    assert job["provider"] == "p"
    assert job["done"] is False
    assert mock.bodies()[0]["background"] is True

    st = lexi.jobs.status("p", "resp_1")
    assert st["state"] == "running" and "text" not in st
    done = lexi.jobs.wait("p", "resp_1", interval=0.01, timeout=5)
    assert done["state"] == "succeeded"
    assert done["text"] == "Answer."


def test_background_respond_polls_to_completion(mock):
    _job_routes(mock)
    r = lexi.respond("p", "go", background=True)
    assert r["text"] == "Answer."


def test_generate_and_upload(mock, tmp_path):
    png = base64.b64encode(b"\x89PNG fake").decode()
    mock.routes[("POST", "/images/generations")] = ok(
        {"data": [{"b64_json": png, "revised_prompt": "a refined cat"}]}
    )
    out = lexi.generate("img", "a cat", out_dir=tmp_path / "out")
    assert out["provider"] == "img"
    [art] = out["artifacts"]
    assert art["revised_prompt"] == "a refined cat"
    with open(art["path"], "rb") as f:
        assert f.read() == b"\x89PNG fake"

    mock.routes[("POST", "/files")] = ok({"id": "file-1"})
    f = tmp_path / "cat.png"
    f.write_bytes(b"img")
    assert lexi.upload("p", f) == {"provider": "p", "file_id": "file-1"}


def test_errors_and_first_run_seeding(mock):
    with pytest.raises(lexi.LexiError, match="unknown provider"):
        lexi.respond("nope", "hi")
    assert issubclass(lexi.LexiError, Exception)
    # The first call seeded the missing defaults (like the CLI), keeping ours.
    assert (mock.home / "aliases.json").exists()
    assert "img:" in (mock.home / "providers" / "providers-config.yaml").read_text()


def test_engine_functions_are_still_top_level():
    assert callable(lexi.compose_request_body)
    assert callable(lexi.validate_definition)
    assert "respond" in lexi.__all__ and "compose_request_body" in lexi.__all__


def test_one_reply_with_text_and_image(mock, tmp_path):
    png = base64.b64encode(b"\x89PNG fake").decode()
    reply = {
        "output": [
            {"type": "image_generation_call", "status": "completed", "result": png},
            {"type": "message", "content": [{"type": "output_text", "text": "Here's your fox."}]},
        ]
    }
    mock.routes[("POST", "/responses")] = ok(reply)
    r = lexi.respond("p", "draw a fox", tools=["image_generation"], out_dir=tmp_path)
    assert r["text"] == "Here's your fox." and r["api"] == "responses"
    [art] = r["artifacts"]
    assert art["path"].endswith("draw-a-fox-1.png") and art["type"] == "image"
    with open(art["path"], "rb") as f:
        assert f.read() == b"\x89PNG fake"

    # Streamed: an `artifact` event arrives before provider_done.
    done = {"type": "response.completed", "response": reply}
    sse = (
        'event: response.output_text.delta\ndata: {"delta":"Here\'s your fox."}\n\n'
        "event: response.completed\ndata: " + json.dumps(done) + "\n\n"
    )
    mock.routes[("POST", "/responses")] = lambda _b: (200, "text/event-stream", sse.encode())
    events = list(lexi.stream("p", "draw a fox", tools=["image_generation"], out_dir=tmp_path))
    kinds = [e["event"] for e in events]
    assert kinds[-2:] == ["artifact", "provider_done"]
    assert events[-2]["path"].endswith("draw-a-fox-2.png")
    assert events[-1]["artifacts"][0]["path"] == events[-2]["path"]


def test_output_image_picks_the_image_api(mock, tmp_path):
    mock.routes[("POST", "/images/generations")] = ok(
        {"data": [{"b64_json": base64.b64encode(b"img").decode()}]}
    )
    r = lexi.respond("img", "a fox", output="image", out_dir=tmp_path)
    assert r["api"] == "image-generations" and r["text"] == ""
    assert r["artifacts"][0]["path"].endswith("a-fox-1.png")


def test_embed(mock, tmp_path):
    mock.routes[("POST", "/embeddings")] = ok({
        "data": [{"index": 1, "embedding": [0.3, 0.4]}, {"index": 0, "embedding": [0.1, 0.2]}],
        "usage": {"prompt_tokens": 2, "total_tokens": 2},
    })
    (mock.home / "providers" / "providers-config.yaml").write_text(
        f"providers:\n  nv:\n    template: nvidia\n    url: {mock.url}\n    api_key: k\n"
    )
    r = lexi.embed("nv", ["a", "b"], set={"input_type": "passage"})
    assert r["api"] == "embeddings" and r["model"] == "nvidia/nemotron-3-embed-1b"
    assert r["embeddings"] == [[0.1, 0.2], [0.3, 0.4]]
    assert (r["count"], r["dimensions"]) == (2, 2)
    sent = mock.bodies()[-1]
    assert sent["input"] == ["a", "b"] and sent["input_type"] == "passage"
    assert lexi.embed("nv", "one text")["count"] == 2  # (the mock always returns two)
    with pytest.raises(lexi.LexiError, match="doesn't produce vector"):
        lexi.embed("nv", "x", model="meta/llama-3.1-70b-instruct")


def test_named_model_picks_its_output(mock, tmp_path):
    # No output= given: the image model's tags pick the image API.
    mock.routes[("POST", "/images/generations")] = ok({"data": [{"b64_json": base64.b64encode(b"i").decode()}]})
    (mock.home / "providers" / "providers-config.yaml").write_text(
        f"providers:\n  oa:\n    template: openai\n    url: {mock.url}\n    api_key: k\n"
    )
    r = lexi.respond("oa", "a fox", model="gpt-image-9", out_dir=tmp_path)
    assert r["api"] == "image-generations" and len(r["artifacts"]) == 1
    assert lexi.models.resolve("oa", "gpt-image-9")["api"] == "image-generations"
    with pytest.raises(lexi.LexiError, match="doesn't produce text"):
        lexi.models.resolve("oa", "gpt-image-9", output="text")


def test_timeout_limits_one_request(mock):
    import time

    def slow(_body):
        time.sleep(2)
        return 200, "application/json", json.dumps(RESPONSE).encode()

    mock.routes[("POST", "/responses")] = slow
    started = time.monotonic()
    with pytest.raises(lexi.LexiError, match="within 1 seconds.*timeout given for this request"):
        lexi.respond("p", "hi", timeout=1)
    assert time.monotonic() - started < 1.9
    with pytest.raises(lexi.LexiError, match="sent nothing for 1 seconds"):
        list(lexi.stream("p", "hi", timeout=1))
    # 0 means no limit for this request; config.json is left alone.
    assert lexi.respond("p", "hi", timeout=0)["text"]
    cfg = mock.home / "config.json"
    assert not cfg.exists() or "request_timeout" not in cfg.read_text()
    with pytest.raises(ValueError, match="whole number of seconds"):
        lexi.respond("p", "hi", timeout=-1)


def test_agents_and_tasks(home, monkeypatch):
    # The agents layer: a fake `claude` as claude-code's command, a task in
    # its own folder whose files come back, another turn, and the config.
    import sys
    from pathlib import Path

    fake = (Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures" / "fake_claude.py").as_posix()
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-ant-lexi")
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{Path(sys.executable).as_posix()}', '{fake}']\n"
    )
    shipped = ["claude-code", "codex", "claude-code-acp", "codex-acp", "gemini", "agy"]
    assert [a["name"] for a in lexi.agents.list()] == shipped
    drivers = lexi.agents.drivers()
    assert [d["name"] for d in drivers] == shipped
    assert [d["kind"] for d in drivers] == ["exec", "exec", "acp", "acp", "acp", "acp"]
    a = lexi.agents.set("claude-code", model="opus", settings={"effort": "high"})
    assert a["model"] == "opus" and a["settings"] == {"effort": "high"}
    with pytest.raises(lexi.LexiError, match="has no setting"):
        lexi.agents.set("claude-code", settings={"nope": 1})

    task = lexi.agents.run("claude-code", "Make it\nWRITE notes.txt hi")
    turn = task["turns"][-1]
    assert turn["status"] == "done" and turn["text"] == "Answer: WRITE notes.txt hi"
    assert [f["name"] for f in turn["files"]] == ["notes.txt"]
    assert Path(turn["files"][0]["path"]).read_text().replace("\r", "") == "hi (claude)\n"
    task = lexi.agents.continue_task("And again")
    assert len(task["turns"]) == 2 and task["turns"][1]["thread"] == "sess-1"
    assert lexi.agents.task()["id"] == task["id"]
    assert [t["id"] for t in lexi.agents.tasks()] == [task["id"]]
    assert lexi.agents.remove_tasks([task["id"]])["removed"] == [task["id"]]
    assert lexi.agents.tasks() == []

    assert lexi.agents.add("claude-opus", "claude-code", model="opus")["driver"] == "claude-code"
    assert lexi.agents.remove("claude-opus")["removed"] is True


def test_agents_trust_copy_and_apply(home, tmp_path):
    # A folder of yours only once trusted; a copy (a git worktree) whose
    # changes apply into it.
    import subprocess
    import sys
    from pathlib import Path

    fake = (Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures" / "fake_claude.py").as_posix()
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{Path(sys.executable).as_posix()}', '{fake}']\n"
    )
    ws = tmp_path / "ws"
    ws.mkdir()
    (ws / "README.md").write_text("# hi\n")
    git = ["git", "-C", str(ws), "-c", "user.name=t", "-c", "user.email=t@example.com"]
    for args in (["init", "-q"], ["config", "core.autocrlf", "false"], ["add", "-A"], ["commit", "-q", "-m", "start"]):
        subprocess.run(git + args, check=True)

    with pytest.raises(lexi.LexiError, match="haven't been allowed"):
        lexi.agents.run("claude-code", "Hi", folder=str(ws))
    assert lexi.agents.is_trusted(str(ws)) is False
    lexi.agents.trust(str(ws))
    assert lexi.agents.is_trusted(str(ws)) is True and len(lexi.agents.trusted()) == 1

    task = lexi.agents.run("claude-code", "Add it\nWRITE notes.txt hi", folder=str(ws), copy=True)
    assert task["turns"][-1]["diff"]["paths"] == ["notes.txt"]
    assert not (ws / "notes.txt").exists()
    d = lexi.agents.diff()
    assert [(f["path"], f["status"]) for f in d["files"]] == [("notes.txt", "added")]
    assert "+hi (claude)" in d["files"][0]["patch"]
    assert lexi.agents.apply(dry_run=True)["applied"] is False
    assert lexi.agents.apply()["applied"] is True
    assert (ws / "notes.txt").read_text().replace("\r", "") == "hi (claude)\n"
    with pytest.raises(lexi.LexiError, match="already in your folder"):
        lexi.agents.apply(task["id"])
    assert lexi.agents.untrust(str(ws)) == []


def test_efforts_start_continue_ship_and_close(home, tmp_path):
    # An effort: the agent works in a worktree under .git/lexi/ on its own
    # branch; shipping pushes one commit by you to a bare "remote".
    import subprocess
    import sys
    from pathlib import Path

    fake = (Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures" / "fake_claude.py").as_posix()
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{Path(sys.executable).as_posix()}', '{fake}']\n"
    )
    remote = tmp_path / "remote.git"
    subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
    repo = tmp_path / "app"
    repo.mkdir()
    (repo / "README.md").write_text("# App\n")

    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q", "-b", "main")
    for k, v in (("user.name", "You"), ("user.email", "you@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
        git("config", k, v)
    git("add", "-A")
    git("commit", "-q", "-m", "start")
    git("remote", "add", "origin", str(remote))
    base = git("rev-parse", "HEAD")

    with pytest.raises(lexi.LexiError, match="haven't been allowed"):
        lexi.efforts.start("Add notes\nWRITE notes.txt hi", repo=str(repo))
    e = lexi.efforts.start("Add notes\nWRITE notes.txt hi", repo=str(repo), trust=True)
    assert e["name"] == "add-notes" and e["base"]["commit"] == base
    a = e["attempts"][0]
    assert (a["branch"], a["paths"], a["status"]) == ("lexi/add-notes/claude-code", ["notes.txt"], "done")
    assert git("status", "--porcelain") == "" and not (repo / "notes.txt").exists()

    e = lexi.efforts.continue_attempt("More\nWRITE more.txt again", repo=str(repo))
    assert e["attempts"][0]["files"] == 2
    assert [x["name"] for x in lexi.efforts.list(str(repo))] == ["add-notes"]

    plan = lexi.efforts.ship(repo=str(repo), pr=False, dry_run=True)
    assert plan["dry_run"] is True and plan["branch"] == "add-notes" and plan["pr"] is None
    r = lexi.efforts.ship(repo=str(repo), pr=False)
    assert r["commit"]
    out = subprocess.run(["git", "-C", str(remote), "log", "-1", "--format=%an%n%P%n%s", "add-notes"],
                         check=True, capture_output=True, text=True).stdout.split("\n")
    assert out[:3] == ["You", base, "Add notes"]

    e = lexi.efforts.close(repo=str(repo))
    assert e["status"] == "closed" and git("branch", "--list", "lexi/*") == ""
    assert lexi.efforts.remove(["add-notes"], repo=str(repo)) == {"removed": ["add-notes"]}
    assert lexi.efforts.list(str(repo)) == []


def test_efforts_compete_check_pick(home, tmp_path):
    # Two agents compete; the check tells them apart; the pick is shipped.
    import subprocess
    import sys
    from pathlib import Path

    fixtures = Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures"
    py = Path(sys.executable).as_posix()
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{py}', '{(fixtures / 'fake_claude.py').as_posix()}']\n"
        f"  codex:\n    command: ['{py}', '{(fixtures / 'fake_codex.py').as_posix()}']\n"
    )
    remote = tmp_path / "remote.git"
    subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
    repo = tmp_path / "app"
    repo.mkdir()
    (repo / "README.md").write_text("# App\n")

    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q", "-b", "main")
    for k, v in (("user.name", "You"), ("user.email", "you@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
        git("config", k, v)
    git("add", "-A")
    git("commit", "-q", "-m", "start")
    git("remote", "add", "origin", str(remote))

    e = lexi.efforts.start("Add a\nWRITE a.txt one", repo=str(repo), compete=["claude-code", "codex"], trust=True)
    assert e["shape"] == "compete" and [a["agent"] for a in e["attempts"]] == ["claude-code", "codex"]
    with pytest.raises(lexi.LexiError, match="pick one first"):
        lexi.efforts.ship(repo=str(repo), pr=False, dry_run=True)
    cmd = f"\"{py}\" -c \"import sys; sys.exit(0 if 'codex' in open('a.txt').read() else 1)\""
    r = lexi.efforts.check(repo=str(repo), command=cmd)
    assert {c["agent"]: c["status"] for c in r["checks"]} == {"claude-code": "fail", "codex": "pass"}
    d = lexi.efforts.diff("codex", repo=str(repo), against="claude-code")
    assert d["against"] == "claude-code" and d["files"][0]["path"] == "a.txt"
    assert lexi.efforts.diff("codex", repo=str(repo))["files"][0]["status"] == "added"
    e = lexi.efforts.review(repo=str(repo))
    assert sorted(rv["reviewer"] for rv in e["reviews"]) == ["claude-code", "codex"]
    e = lexi.efforts.synthesize(repo=str(repo), from_="codex", by="claude-code")
    synth = [a for a in e["attempts"] if a["id"] == "synth"][0]
    assert synth["from"] == "codex" and synth["branch"] == "lexi/add-a/synth"
    with pytest.raises(ValueError):
        lexi.efforts.pick(repo=str(repo))
    lexi.efforts.pick("codex", repo=str(repo))
    r = lexi.efforts.ship(repo=str(repo), pr=False)
    assert r["agent"] == "codex"
    lexi.efforts.close(repo=str(repo))


def test_efforts_triage_shape_review_budget(home, tmp_path):
    # Triage sizes it; the recommendation (solo + review) becomes its shape;
    # the reviewer reviews; a budget stops the next step.
    import subprocess
    import sys
    from pathlib import Path

    fixtures = Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures"
    py = Path(sys.executable).as_posix()
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{py}', '{(fixtures / 'fake_claude.py').as_posix()}']\n"
        f"  codex:\n    command: ['{py}', '{(fixtures / 'fake_codex.py').as_posix()}']\n"
    )
    repo = tmp_path / "app"
    repo.mkdir()
    (repo / "README.md").write_text("# App\n")

    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q", "-b", "main")
    for k, v in (("user.name", "You"), ("user.email", "you@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
        git("config", k, v)
    git("add", "-A")
    git("commit", "-q", "-m", "start")

    e = lexi.efforts.start("Tweak MEDIUM\nWRITE m.txt x", repo=str(repo), triage=True, trust=True)
    assert e["shape"] == "triage" and e["attempts"] == []
    e = lexi.efforts.triage(repo=str(repo))
    assert e["triage"]["recommendation"] == {"shape": "solo_review", "agents": ["claude-code"], "reviewer": "codex"}
    e = lexi.efforts.shape(repo=str(repo))
    assert e["shape"] == "solo_review" and e["reviewer"] == "codex"
    e = lexi.efforts.implement(repo=str(repo))
    assert e["attempts"][0]["paths"] == ["m.txt"]
    e = lexi.efforts.review(repo=str(repo))
    assert e["reviews"][0]["reviewer"] == "codex"
    e = lexi.efforts.budget(0.05, repo=str(repo))
    assert e["cost"]["usd"] == 0.2 and e["budget_usd"] == 0.05
    with pytest.raises(lexi.LexiError, match="budget"):
        lexi.efforts.continue_attempt("More", repo=str(repo))
    assert lexi.efforts.budget(None, repo=str(repo))["budget_usd"] is None


def test_efforts_design_discussed_written_approved(home, tmp_path):
    # The agents discuss it, the editor writes the doc, you approve it, and
    # the attempt starts from it.
    import subprocess
    import sys
    from pathlib import Path

    fixtures = Path(__file__).resolve().parents[2] / "lexi-cli-rs" / "tests" / "fixtures"
    py = Path(sys.executable).as_posix()
    (home / "agents").mkdir()
    (home / "agents" / "agents.yaml").write_text(
        f"agents:\n  claude-code:\n    command: ['{py}', '{(fixtures / 'fake_claude.py').as_posix()}']\n"
        f"  codex:\n    command: ['{py}', '{(fixtures / 'fake_codex.py').as_posix()}']\n"
    )
    repo = tmp_path / "app"
    repo.mkdir()
    (repo / "README.md").write_text("# App\n")

    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q", "-b", "main")
    for k, v in (("user.name", "You"), ("user.email", "you@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
        git("config", k, v)
    git("add", "-A")
    git("commit", "-q", "-m", "start")

    e = lexi.efforts.start("Add b\nWRITE b.txt two", repo=str(repo), agent="codex", run=False, trust=True)
    e = lexi.efforts.design(
        "One file.\nWRITE docs/design/add-b.md Plan: one file",
        repo=str(repo),
        agents=["claude-code", "codex"],
        editor="codex",
    )
    assert e["design"]["text"].strip() == "Plan: one file (codex)"
    assert [m["from"] for m in e["design"]["thread"]] == ["you", "claude-code", "codex", "codex"]
    with pytest.raises(lexi.LexiError, match="isn't approved"):
        lexi.efforts.implement(repo=str(repo))
    e = lexi.efforts.approve_design(repo=str(repo))
    commit = e["design"]["approved"]["commit"]
    e = lexi.efforts.implement(repo=str(repo))
    a = e["attempts"][0]
    assert a["base"] == commit and a["paths"] == ["b.txt"]
