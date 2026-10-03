# Fusion CAM tools

Run tests with `nix develop -c python -m pytest -q`. Python import names and Fusion add-in IDs remain stable for compatibility.

Reusable calculator code lives in `mymill_feeds/`; Fusion adapters live in `fusion_addins/`. Add future independent utilities as sibling packages and add-ins, sharing pure calculation code rather than importing Fusion APIs into the core.

Machine configuration, calibration, and live tool catalogs belong to an external configuration checkout selected with `FUSION_CAM_CONFIG_ROOT`. Never deploy or edit LinuxCNC runtime files during ordinary utility work. Test fixtures are frozen examples, not live machine configuration.

Coordinate edits between the existing engine and Fusion discussions. Source checks do not establish live Fusion Apply/Cancel behavior or physical machining validation.
