# FE Runtime Workspace Fixture

This trimmed workspace mirrors the package-setup and path-management cues that repeatedly showed up in the sampled replication packages.

- `code/master.do` is the intended entrypoint.
- `config_setup/00_requirements.do` contains `capture which`, `ssc install`, and `net install` setup lines.
- `analysis/02_tables.do` points at a restricted dataset that is intentionally not included in the fixture.

The public sample input is checked in only to keep the workspace inspectable. The confidential panel used for the full FE workflow is intentionally omitted.
