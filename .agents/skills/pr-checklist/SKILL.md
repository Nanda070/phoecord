---
name: pr-checklist
description: Verify PhoeCord changes and prepare the task pull request.
---

Use small commits on a dedicated codex/<name> branch. Review the diff against the target branch and the scope in AGENTS.md. Run each check from the repository root and resolve failures before opening the PR.

```sh
cargo fmt --all --check
cargo clippy -q --workspace --all-targets -- -D warnings
cargo test -p phoecord-plugins
python scripts/check_i18n.py
python scripts/gen_decisions.py --check
```

Also run cargo test -p for each additional changed crate and any further checks listed in AGENTS.md. Push the task branch and open one PR describing what changed, why, what is NOT done and why, and how to test. Include exact verification commands.
