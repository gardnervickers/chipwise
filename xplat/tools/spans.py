import json, sys
p = json.load(open(sys.argv[1]))
out = {}
for prog in p.get("programs", []):
    for tp in prog.get("toolpaths", []):
        out[f'{prog.get("setup")}/{tp["op"]}'] = tp["spans"]
outcomes = {k: v for k, v in (p.get("operation_outcomes") or {}).items()} if isinstance(p.get("operation_outcomes"), dict) else p.get("operation_outcomes")
json.dump({"spans": out, "outcomes": outcomes, "warnings": p.get("warnings")}, sys.stdout, indent=1, sort_keys=True)
