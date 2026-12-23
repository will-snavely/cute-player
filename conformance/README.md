# Conformance cases

Each file is a show, a script of what the operator does, and every event that
must follow, as [RUNTIME.md](../RUNTIME.md) §10 describes. A cute player
passes when its engine produces the same events for every case.

The expected events were worked out by hand from RUNTIME.md. The reference
engine (`cute.runtime`) is checked against them by `tests/test_runtime.py`.
When the spec changes, change the cases with it.
