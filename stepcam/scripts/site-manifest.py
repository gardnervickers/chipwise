#!/usr/bin/env python3
"""Record output bytes; source provenance is retained alongside the dependency pins."""
import hashlib,json,sys
from pathlib import Path
root=Path(sys.argv[1]).resolve()
files={str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(root.rglob('*')) if p.is_file() and p.name!='artifact-manifest.json'}
(root/'artifact-manifest.json').write_text(json.dumps({'format':'chipwise-published-backend-site','version':1,'files':files},sort_keys=True,indent=2)+'\n')
