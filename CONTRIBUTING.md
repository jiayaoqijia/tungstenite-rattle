# Contributing

The current branch is a private checkpoint. Keep all experiments local. Read SOUNDNESS.md and run
`./tests/run.sh` on x86-64 Linux. Record the toolchain revisions, commands and counts with every change.
A proof verdict requires a successful Bazel build. Retain the existing contracts and proof coverage.

For wire changes, derive the model from the RFC, add positive and negative transcripts and compare both roles.
Test partial reads and incomplete writes. A mutation should leave an open contract or a proof over the wrong
value. Syntax and type errors do not count. Restore sources and recheck the original build.

Before release, finish the opening handshake and reusable stream adapter, obtain an independent review,
test with independent peers, run a fresh build and scan source history for secrets. Keep test data synthetic.
