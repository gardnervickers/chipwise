"""Capture and render the capabilities advertised by a served workbench."""

from datetime import datetime, timezone
import json
from urllib.parse import urljoin
from urllib.request import urlopen


GROUPS = {
    "operations": "Operation kinds",
    "materials": "Materials",
    "machines": "Machine profiles",
    "axis_modes": "Axis modes",
    "posts": "Posts",
}


def fetch_rows(server_url, endpoint):
    url = urljoin(server_url, endpoint)
    try:
        with urlopen(url, timeout=10) as response:
            rows = json.load(response)
        if not isinstance(rows, list):
            raise ValueError("expected a JSON array")
    except (OSError, ValueError) as error:
        raise ValueError(f"Cannot capture {url}: {error}. Supply --feature-set FILE for offline preparation.") from error
    return rows


def named_rows(rows):
    return [{"id": row["id"], "label": row["name"]} for row in sorted(rows, key=lambda row: row["id"])]


def axis_modes(machines):
    modes = {}
    if machines:
        modes["3-axis"] = "3-axis"
    for machine in machines:
        rotary_count = len(set(machine.get("rotaryAxes", [])))
        if rotary_count == 1:
            modes["3+1-indexed"] = "3+1 indexed"
        if rotary_count >= 2:
            modes["3+2-indexed"] = "3+2 indexed"
            # The rotary letters establish the joints. Continuous interpolation
            # needs an explicit mode declaration, which current rows may omit.
            if "5-axis-continuous" in machine.get("axisModes", []):
                modes["5-axis-continuous"] = "5-axis continuous"
    return [{"id": mode, "label": modes[mode]} for mode in sorted(modes)]


def capture_feature_set(server_url, server_commit):
    kinds = fetch_rows(server_url, "/api/next/kinds")
    picker = fetch_rows(server_url, "/api/operation-kinds")
    materials = fetch_rows(server_url, "/api/materials")
    machines = fetch_rows(server_url, "/api/machines")
    posts = fetch_rows(server_url, "/api/posts")

    # The picker is the user-facing list: one row per kind, with its label.
    # Registry IDs only say which native kinds can plan; aliases resolve to
    # the picker row of their native kind.
    registered = set(kinds)
    operations = {}
    for row in picker:
        if row.get("available") is False or row.get("nativeKind", row["id"]) not in registered:
            continue
        operations.setdefault(row["id"], row["name"])
    snapshot = {
        "version": 1,
        "server_url": server_url,
        "server_commit": server_commit,
        "fetched_utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "operations": [{"id": kind, "label": operations[kind]} for kind in sorted(operations)],
        "materials": named_rows(materials),
        "machines": named_rows(machines),
        "axis_modes": axis_modes(machines),
        "posts": named_rows(posts),
    }
    return validate_feature_set(snapshot)


def validate_feature_set(snapshot):
    if not isinstance(snapshot, dict) or snapshot.get("version") != 1:
        raise ValueError("expected a version 1 feature set")
    for key in ("server_url", "server_commit", "fetched_utc"):
        if not isinstance(snapshot.get(key), str) or not snapshot[key].strip():
            raise ValueError(f"feature set needs {key}")
    for group in GROUPS:
        rows = snapshot.get(group)
        if not isinstance(rows, list) or any(
            not isinstance(row, dict) or any(not isinstance(row.get(key), str) or not row[key]
                                            for key in ("id", "label")) for row in rows
        ):
            raise ValueError(f"feature set needs a list of id and label rows for {group}")
    return snapshot


def load_feature_set(path):
    try:
        with path.open(encoding="utf-8") as stream:
            return validate_feature_set(json.load(stream))
    except (OSError, ValueError) as error:
        raise ValueError(f"Cannot load feature set {path}: {error}") from error


def feature_ids(snapshot):
    return {row["id"] for group in GROUPS for row in snapshot[group]}


def render_features(snapshot):
    lines = []
    for group, title in GROUPS.items():
        entries = ", ".join(f"`{row['id']}` ({row['label']})" for row in snapshot[group])
        lines.append(f"- **{title}** — {entries or 'None listed'}")
    return "\n".join(lines)


def render_snapshot(snapshot):
    return (f"# Workbench feature set\n\nServer {snapshot['server_url']}\n\n"
            f"Commit `{snapshot['server_commit']}`, fetched {snapshot['fetched_utc']}.\n\n"
            f"{render_features(snapshot)}\n")
