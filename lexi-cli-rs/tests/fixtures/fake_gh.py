"""A stand-in for GitHub's CLI in tests: it logs how it was called and the
description it read on stdin (to $FAKE_GH_LOG). `pr create` prints a pull
request's URL; `pr view URL --json comments,reviews` and `api
repos/o/r/pulls/7/comments` give its review comments — one from long ago
(before anything was shipped) and the rest dated far ahead. With
$FAKE_GH_FAIL set it fails, as gh does when it isn't signed in."""

import json
import os
import sys

args = sys.argv[1:]
# UTF-8, as gh reads it (Windows would decode it in its code page).
body = sys.stdin.buffer.read().decode("utf-8") if "--body-file" in args else None
log = os.environ.get("FAKE_GH_LOG")
if log:
    with open(log, "a", encoding="utf-8") as f:
        f.write(json.dumps({"argv": args, "body": body, "cwd": os.getcwd()}) + "\n")
if os.environ.get("FAKE_GH_FAIL"):
    sys.stderr.write("To get started with GitHub CLI, please run:  gh auth login\n")
    sys.exit(4)
if args[:2] == ["pr", "create"]:
    print("Creating pull request for x into main in o/r\n")
    print("https://github.com/o/r/pull/7")
elif args[:2] == ["pr", "view"]:
    print(json.dumps({
        "comments": [
            {"author": {"login": "rev"}, "body": "An old note", "createdAt": "2000-01-01T00:00:00Z"},
            {"author": {"login": "rev"}, "body": "Please handle\nthe empty case", "createdAt": "2999-01-01T00:00:00Z"},
        ],
        "reviews": [
            {"author": {"login": "lead"}, "body": "Close; see the notes", "state": "CHANGES_REQUESTED",
             "submittedAt": "2999-01-01T00:00:01Z"},
            {"author": {"login": "lead"}, "body": "", "state": "COMMENTED", "submittedAt": "2999-01-01T00:00:03Z"},
        ],
    }))
elif args[:2] == ["api", "repos/o/r/pulls/7/comments"]:
    print(json.dumps([
        {"user": {"login": "rev"}, "body": "Name this better", "path": "a.txt", "line": 1,
         "created_at": "2999-01-01T00:00:02Z"},
    ]))
