"""Run independent calculations in worker processes.

A recipe run or a dashboard batch is many calculations that share nothing: each is deterministic and
reads only its own inputs. Running them in separate processes gives exactly the results of running them
one after another, in less time on a machine with several cores.
"""

from __future__ import annotations

import os
from typing import Any, Callable, Sequence


def default_workers() -> int:
    """One worker process per core."""
    return os.cpu_count() or 1


def run_in_order(function: Callable[..., Any], tasks: Sequence[tuple], workers: int) -> list[Any]:
    """Return [function(*task) for task in tasks], computed in up to `workers` processes.

    A task that raises in a worker is run again in this process, so its error is raised exactly as it is
    without workers, and the tasks after it are not looked at. With one worker, or when worker processes
    cannot be started, every task runs here, one after another.
    """
    workers = min(workers, len(tasks))
    if workers <= 1:
        return [function(*task) for task in tasks]
    import multiprocessing
    from concurrent.futures import ProcessPoolExecutor

    try:
        # Spawned workers start clean on every platform, as they do by default on macOS.
        with ProcessPoolExecutor(max_workers=workers, mp_context=multiprocessing.get_context("spawn")) as pool:
            futures = [pool.submit(_attempt, function, task) for task in tasks]
            outcomes = [future.result() for future in futures]
    except Exception:
        # The pool itself failed, such as workers that could not start; _attempt catches the tasks' own errors.
        return [function(*task) for task in tasks]
    return [value if succeeded else function(*task) for task, (succeeded, value) in zip(tasks, outcomes)]


def _attempt(function: Callable[..., Any], task: tuple) -> tuple[bool, Any]:
    try:
        return True, function(*task)
    except Exception:
        return False, None
