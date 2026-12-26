# LLVM 22 compatibility backport

This directory contains the unmodified crates.io `bindgen 0.69.5` package except for
`Type::declaration` in `clang.rs`, which now prefers the declaration's definition,
and removal of trailing whitespace in the upstream README. Cargo registry cache
metadata files are omitted. The original BSD-3-Clause `LICENSE` is retained.

LLVM 22 changed `clang_getTypeDeclaration`: for a forward-declared record it can
return the forward declaration even when a complete definition exists. Old
bindgen therefore emits `whisper_full_params { _address: u8 }`, causing all 71
field-access errors in `whisper-rs 0.13.2`.

The correction backports upstream [PR 3278](https://github.com/rust-lang/rust-bindgen/pull/3278)
(released in bindgen 0.72.1). It retains the fallback for genuinely opaque types.
No dependency versions, Whisper engine, model artifacts, features or MSRV change.
The Cargo patch applies only to compatible 0.69.5 requirements; other bindgen
versions in the workspace are unaffected.

Remove this patch only as part of a separately reviewed Whisper/dependency
upgrade with a bindings generator that includes the upstream correction.

Regression: `crates/familiar-audio/tests/whisper_bindings.rs` references every
parameter field and the three nested sampling fields. Verification must unset
`WHISPER_DONT_GENERATE_BINDINGS` and use a fresh Cargo target directory: the
Linux fixture's bundled-bindings shortcut would otherwise conceal the bug.

Verified with actual libclang 22.1.8 on Linux: fresh binding generation reproduced
all 71 E0609 errors before the patch and compiled afterward. Native all-field
regression passed; workspace all-features tests passed (331, five ignored), as did
no-default tests (325, four ignored), strict Clippy, formatting and docs. Audit
passed with existing warnings; cargo-deny still reports pre-existing repository
advisory/license/wildcard blockers. Windows/MSVC build acceptance is not yet
verified; the reported Windows failure has the identical incomplete-struct shape.
