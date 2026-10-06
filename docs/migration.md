# Extraction provenance

Source: `gardnervickers/mymill`, HEAD `2691c1ca` on 2026-10-03, plus the current uncommitted calculator and Fusion work. Selected-path history was exported into this new repository; original commit hashes change because trees contain only selected paths. The source Git history is untouched and a full bundle, staged/working patches, uncommitted-file archive, and SHA-256 source manifest are retained locally in the migration coordinator's `migration-evidence/` directory.

The source snapshot was checked byte-for-byte before migration adaptations. Machine configuration and controller code remain in mymill. Frozen machine/catalog fixtures exist only for portable regression tests. The original utility source remains as a rollback copy; use this repository for future development. No source deletion or history rewriting was performed.

Existing discussions are preserved:
- Engine: `01a0ff93-dab4-7981-ad62-86f54b4d1916`, Review feeds and speeds math.
- Fusion: `01a0fdb9-bb5e-7fa1-b053-90edbd8853a2`, Find SMW fixture adapter work.

The supported task API does not expose arbitrary repository/cwd reassociation. Those discussions receive the new absolute working path without replacing their context.


## Chipwise naming

The extracted `fusion-cam-tools` checkout was renamed to `chipwise` on
2026-10-05, preserving its Git history and current calculator/add-in work.
The former checkout path is a compatibility symlink to the same project.
The private GitHub repository is `gardnervickers/chipwise`. Machine configuration
remains external in `mymill`; Fusion registrations and ignored runtime metadata
are refreshed by the installer. Python imports, legacy CLI commands, add-in IDs,
and tool-attribute namespaces stay compatible. No controller deployment is part
of this move.
