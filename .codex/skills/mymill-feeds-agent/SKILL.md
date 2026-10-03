---
name: mymill-feeds-agent
description: Use when you need feeds and speeds, tool catalog lookups, or profile inspection from this repo's mymill calculator. This skill uses the machine-readable `mymill-feeds-agent` CLI for deterministic JSON output that works well for Codex and ChatGPT agents.
---

# Mymill Feeds Agent

Use this skill when the task is to inspect the calculator data or compute feeds and speeds from this repository. Prefer it over the TUI whenever the caller is another agent, automation, or a user asking for structured output.

## Quick Start

Run from the fusion-cam-tools repository root. For the local mill and catalog, first set `FUSION_CAM_CONFIG_ROOT=/Users/gardnervickers/src/github.com/gardnervickers/mymill`; machine-specific configuration remains in that checkout. Prefer the packaged entrypoint:

```sh
nix run .#mymill-feeds-agent -- list-tools
```

If you are already inside the dev shell, this is equivalent:

```sh
env PYTHONPATH=. python -m mymill_feeds.agent_cli list-tools
```

## Workflow

1. Discover valid IDs first when the request names a tool or strategy loosely.
2. Prefer `tool_id` over `tool_number`; `tool_number` can fall back to legacy metadata.
3. Use `recommend` for calculations and read the JSON response instead of scraping human text.
4. On failures, inspect `error.message` and `error.best_attempt` before concluding the envelope is impossible.

## Common Commands

List available profiles:

```sh
nix run .#mymill-feeds-agent -- list-profiles
nix run .#mymill-feeds-agent -- list-profiles materials
```

List calculator tools:

```sh
nix run .#mymill-feeds-agent -- list-tools
```

Inspect one tool:

```sh
nix run .#mymill-feeds-agent -- show-tool --tool-id speed_tiger_1_4_3fl
```

Compute a recommendation from flags:

```sh
nix run .#mymill-feeds-agent -- recommend \
  --tool-id speed_tiger_1_4_3fl \
  --material aluminum \
  --strategy adaptive_roughing \
  --doc-mm 2.0 \
  --woc-mm 1.0
```

For larger requests, pass one JSON object with `--input <path>` or `--input -`. See [references/examples.md](references/examples.md).

## Request Rules

- `recommend` requires exactly one of `tool`, `tool_id`, or `tool_number`.
- `material` is required.
- `doc_mm` and `woc_mm` each need either:
  a fixed scalar like `2.0`, or
  a range object with `min` and `max`.
- `strategy` defaults to `standard`.
- CLI flags override fields from `--input`.
- Default machine is `mymill`. Use `machine_ini` plus optional `machine_calibration` only when you specifically need LinuxCNC envelope import.

## Response Contract

Every response is JSON with:

- `ok`: success boolean
- `schema_version`: current response schema version
- `command`: executed subcommand

`recommend` success responses also include:

- `machine`, `tool`, `material`, `strategy`
- `constraints`: the resolved calculation envelope
- `defaults`: how surface speed and chipload defaults were derived
- `result`: the final cut recommendation

Failed `recommend` responses include:

- `error.type`
- `error.message`
- `error.best_attempt` when the solver found a closest invalid candidate

## Agent Guidance

- Summarize the important fields for the user instead of pasting the entire JSON unless they ask for raw output.
- If the user gives ambiguous tool names, run `list-tools` first and choose the matching `tool_id` explicitly.
- If the user asks for "best" settings without DOC/WOC, ask for them or propose a reasonable envelope and state the assumption.
- If `ok` is `false` but `best_attempt` exists, report the nearest feasible-looking candidate and the limiting constraints.
