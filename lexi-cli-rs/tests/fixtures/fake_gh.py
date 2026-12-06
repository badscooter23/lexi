"""A stand-in for GitHub's CLI (`gh pr create`) in tests: it logs how it was
called and the description it read on stdin (to $FAKE_GH_LOG), and prints a
pull request's URL. With $FAKE_GH_FAIL set it fails, as gh does when it
isn't signed in."""

import json
import os
import sys

args = sys.argv[1:]
body = sys.stdin.read() if "--body-file" in args else None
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
