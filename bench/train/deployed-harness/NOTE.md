# deployed-harness (copy)

Source of the Rust harness that runs the app's deployed numeric configuration (NumA v6-small, NumB
candidate, Indic readers, agreement) on line crops for `gate_v3.py` (rules v3, rule 3). It builds
inside a worktree of the app branch at `tools/deployed-harness/` (path dependencies and a `[patch]`
on `models`, see README.md). This copy keeps the code with the gate; it is not a workspace member.
