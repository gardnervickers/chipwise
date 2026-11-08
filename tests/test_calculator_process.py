"""The calculator process that stays running answers as a fresh `python -m` process does. The add-in's
client replaces it when the code or settings change, and falls back to a fresh process on any trouble."""
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import textwrap
import types
from pathlib import Path

import pytest

from mymill_feeds import calculator_server

REPO = Path(__file__).parents[1]
_spec = importlib.util.spec_from_file_location("calculator_client", REPO / "fusion_addins/MymillCuttingData/calculator_client.py")
client = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(client)

PANEL, WORKSPACE = "mymill_feeds.panel_cli", "mymill_feeds.workspace_cli"


def _request(**changes):
    request = {
        "strategy": "adaptive2d", "aggressiveness": 50, "max_doc_mm": 3, "max_woc_mm": 1.27,
        "material": "aluminum", "machine_profile": "mymill",
        "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                 "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
    }
    request.update(changes)
    return request


def _config(repo=REPO):
    return {"repo": str(repo), "python": sys.executable, "config_root": os.environ["FUSION_CAM_CONFIG_ROOT"],
            "native": str(REPO / "target/release/chipwise-feeds-native")}


def _gone(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    return False


def _touch(path):
    stat = path.stat()
    os.utime(path, ns=(stat.st_atime_ns, stat.st_mtime_ns + 1_000_000_000))


@pytest.fixture
def calculator():
    logged = []
    calculator = client.Calculator(log=logged.append)
    calculator.logged = logged
    yield calculator
    calculator.stop()


def _fake_repo(tmp_path, server, panel='import sys\nprint("fresh:" + sys.stdin.read())\n'):
    """A repository whose calculator_server and panel_cli are the given scripts."""
    package = tmp_path / "mymill_feeds"
    package.mkdir()
    (package / "__init__.py").write_text("")
    (package / "calculator_server.py").write_text(textwrap.dedent(server))
    (package / "panel_cli.py").write_text(panel)
    return tmp_path


def test_answers_match_a_fresh_process(calculator):
    config = _config()
    jobs = [{"id": str(i), "fingerprint": f"f{i}", "revision": "1", "request": _request(aggressiveness=8 * i)}
            for i in range(12)]
    cases = [
        (PANEL, json.dumps(_request())),
        (PANEL, json.dumps(_request(material="steel_1018", aggressiveness=80))),
        (PANEL, json.dumps(_request(max_doc_mm=100))),
        (PANEL, "{not json"),
        (WORKSPACE, json.dumps({"jobs": jobs[:2]})),
        # Twelve jobs run in worker processes, which the calculator process starts.
        (WORKSPACE, json.dumps({"jobs": jobs})),
        (WORKSPACE, json.dumps({"action": "catalog"})),
    ]
    for command, text in cases:
        fresh = client.run_once(config, command, text, 60)
        running = calculator.run(config, command, text, 60)
        assert (running.stdout, running.returncode) == (fresh.stdout, fresh.returncode), text[:80]
    assert calculator.logged == []


def test_one_process_answers_every_calculation(calculator):
    config = _config()
    calculator.warm(config)
    pid = calculator.pid
    assert pid is not None
    for aggressiveness in (20, 50, 80):
        answer = calculator.run(config, PANEL, json.dumps(_request(aggressiveness=aggressiveness)), 60)
        assert json.loads(answer.stdout)["ok"]
    assert calculator.pid == pid


def test_code_data_or_settings_changes_start_a_new_process(calculator, tmp_path):
    for folder in ("mymill_feeds", "fusion_addins"):
        shutil.copytree(REPO / folder, tmp_path / folder, ignore=shutil.ignore_patterns("__pycache__"))
    config = _config(tmp_path)
    text = json.dumps(_request())
    expected = client.run_once(config, PANEL, text, 60).stdout
    pids = []

    def calculate():
        assert calculator.run(config, PANEL, text, 60).stdout == expected
        pids.append(calculator.pid)

    calculate()
    calculate()
    assert pids[0] == pids[1]
    for changed in ("mymill_feeds/engine.py", "mymill_feeds/data/tapping_speeds.yaml",
                    "fusion_addins/MymillCuttingData/operation_contract.py"):
        _touch(tmp_path / changed)
        calculate()
    config = {**config, "config_root": str(tmp_path / "elsewhere")}
    expected = client.run_once(config, PANEL, text, 60).stdout
    calculate()
    started = pids[1:]
    assert None not in started and len(set(started)) == len(started)
    assert all(_gone(pid) for pid in started[:-1])


def test_a_calculation_while_the_process_is_busy_runs_in_a_fresh_process(calculator):
    config = _config()
    text = json.dumps(_request())
    with calculator._busy:
        answer = calculator.run(config, PANEL, text, 60)
    assert answer.stdout == client.run_once(config, PANEL, text, 60).stdout
    assert calculator.pid is None


def test_a_calculation_that_runs_out_of_time_fails_as_before_and_stops_the_process(calculator, tmp_path):
    config = _config(_fake_repo(tmp_path, """
        import json, sys, time
        print(json.dumps({"ready": True}), flush=True)
        for line in sys.stdin:
            time.sleep(60)
    """))
    calculator.warm(config)
    pid = calculator.pid
    with pytest.raises(subprocess.TimeoutExpired) as error:
        calculator.run(config, PANEL, "{}", 0.5)
    assert str(error.value) == str(subprocess.TimeoutExpired([sys.executable, "-m", PANEL], 0.5))
    assert calculator.pid is None and _gone(pid)


def test_a_process_that_stops_hands_the_calculation_to_a_fresh_process(calculator, tmp_path):
    config = _config(_fake_repo(tmp_path, """
        import json, sys
        print(json.dumps({"ready": True}), flush=True)
        sys.stdin.readline()
        sys.exit(3)
    """))
    assert calculator.run(config, PANEL, "abc", 10).stdout == "fresh:abc\n"
    assert len(calculator.logged) == 1
    calculator.warm(config)
    assert calculator.pid is not None


def test_a_process_that_cannot_start_is_not_retried_until_something_changes(calculator, tmp_path):
    repo = _fake_repo(tmp_path, """
        from pathlib import Path
        with open(Path(__file__).parents[1] / "starts", "a") as starts:
            starts.write("x")
        raise SystemExit(1)
    """)
    config = _config(repo)
    assert calculator.run(config, PANEL, "abc", 10).stdout == "fresh:abc\n"
    assert calculator.run(config, PANEL, "def", 10).stdout == "fresh:def\n"
    assert (repo / "starts").read_text() == "x"
    _touch(repo / "mymill_feeds/calculator_server.py")
    assert calculator.run(config, PANEL, "ghi", 10).stdout == "fresh:ghi\n"
    assert (repo / "starts").read_text() == "xx"


def test_output_written_past_sys_stdout_stays_out_of_the_answers(calculator, tmp_path):
    repo = _fake_repo(tmp_path, "", panel=textwrap.dedent("""
        import os, subprocess, sys
        def main():
            os.write(1, b"straight to file descriptor 1\\n")
            subprocess.run([sys.executable, "-c", "print('from a child process')"])
            print("answer:" + sys.stdin.read())
            return 0
    """))
    shutil.copy(REPO / "mymill_feeds/calculator_server.py", repo / "mymill_feeds/calculator_server.py")
    (repo / "mymill_feeds/workspace_cli.py").write_text("def main():\n    return 0\n")
    config = _config(repo)
    calculator.warm(config)
    pid = calculator.pid
    for text in ("one", "two"):
        answer = calculator.run(config, PANEL, text, 10)
        assert (answer.stdout, answer.returncode) == (f"answer:{text}\n", 0)
    assert calculator.pid == pid and calculator.logged == []


def test_stop_ends_the_process(calculator):
    calculator.warm(_config())
    pid = calculator.pid
    calculator.stop()
    assert calculator.pid is None and _gone(pid)


def test_the_server_passes_input_output_and_exit_status():
    def main():
        print(sys.stdin.read().upper())
        raise SystemExit(4)

    stdout = sys.stdout
    assert calculator_server.run(types.SimpleNamespace(main=main), "abc") == {"stdout": "ABC\n", "stderr": "", "returncode": 4}
    assert sys.stdout is stdout


def test_the_server_reports_an_uncaught_error_as_python_does():
    def main():
        print("partial")
        raise RuntimeError("boom")

    answer = calculator_server.run(types.SimpleNamespace(main=main), "")
    assert (answer["stdout"], answer["returncode"]) == ("partial\n", 1)
    assert answer["stderr"].startswith("Traceback (most recent call last):")
    assert answer["stderr"].endswith("RuntimeError: boom\n")
