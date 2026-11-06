"""A calculator process that stays running for the Fusion palette.

Each palette calculation used to start a fresh Python process, and starting Python and importing the
calculator takes longer than most calculations. This process imports the calculator once, then runs the
same commands for as long as the palette keeps it, with the same output.

A request is one JSON line on stdin: {"command": "mymill_feeds.panel_cli", "stdin": "<its input>"}. The
command's main() runs with that text as its stdin, and the answer is one JSON line on stdout:
{"stdout": ..., "stderr": ..., "returncode": ...}, what `python -m <command>` prints and exits with for
the same input. The first line out is {"ready": true, "pid": ...} once the calculator is imported. The
process exits when its stdin closes. fusion_addins/MymillCuttingData/calculator_client.py runs it.
"""

from __future__ import annotations

import importlib
import io
import json
import os
import sys
import traceback
from typing import IO, Any

COMMANDS = ("mymill_feeds.panel_cli", "mymill_feeds.workspace_cli")


def main() -> None:
    # Answers go to a private copy of stdout. File descriptor 1 then points at stderr and stdin at the null
    # device, so nothing printed by a calculation, or by the worker processes a large batch starts (they
    # inherit both), can mix into the answers or read the requests.
    requests = os.fdopen(os.dup(0), "r", encoding="utf-8")
    answers = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    serve(requests, answers)


def serve(requests: IO[str], answers: IO[str]) -> None:
    """Answer each request line until the requests end."""
    commands = {name: importlib.import_module(name) for name in COMMANDS}
    _send(answers, {"ready": True, "pid": os.getpid()})
    for line in requests:
        request = json.loads(line)
        command = commands.get(request.get("command"))
        if command is None:
            _send(answers, {"error": f"Unknown command: {request.get('command')!r}"})
        else:
            _send(answers, run(command, request["stdin"]))


def run(command: Any, text: str) -> dict[str, Any]:
    """What `python -m <command>` prints and exits with, given this text as stdin."""
    saved = sys.stdin, sys.stdout, sys.stderr
    sys.stdin, sys.stdout, sys.stderr = io.StringIO(text), io.StringIO(), io.StringIO()
    try:
        try:
            code = command.main()
        except SystemExit as exit:
            code = exit.code
        except Exception:
            # Python prints an uncaught error's traceback to stderr and exits with 1.
            traceback.print_exc()
            code = 1
        returncode = _exit_status(code)
        return {"stdout": sys.stdout.getvalue(), "stderr": sys.stderr.getvalue(), "returncode": returncode}
    finally:
        sys.stdin, sys.stdout, sys.stderr = saved


def _exit_status(code: Any) -> int:
    # As SystemExit does: None is success, an integer is the status, anything else is printed and fails.
    if code is None:
        return 0
    if isinstance(code, int):
        return code
    print(code, file=sys.stderr)
    return 1


def _send(answers: IO[str], message: dict[str, Any]) -> None:
    answers.write(json.dumps(message) + "\n")
    answers.flush()


if __name__ == "__main__":
    main()
