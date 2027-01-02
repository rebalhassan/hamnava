# Window handle race backport

This directory contains the crates.io `tauri-runtime-wry 2.11.4` package, changed
only in `src/lib.rs`. Cargo registry metadata and the package `Cargo.lock` are
omitted. The original licenses are retained.

Every window, webview and app handle carries a `Context`, which held tao's
`EventLoopWindowTarget` and, inside it, a non-atomic `Rc`. Cloning or dropping a
handle on a background thread while the main thread did the same lost updates to
the reference count. The target was then freed while in use, and Hamnava crashed
at random places (0xc000001d, 0xc0000005, 0xc0000374) minutes to hours later.

The correction backports upstream [PR 15411](https://github.com/tauri-apps/tauri/pull/15411)
(released in tauri-runtime-wry 2.13.0): `Wry` keeps the only strong reference on
the main thread and each `Context` holds a `Weak`. Upstream's replacement of
unrelated `unwrap()` calls is left out. `WryHandle`'s monitor getters, which read
the target from any thread in 2.11.4, now ask the main thread, as later upstream
releases do.

Remove this patch when `tauri` is upgraded to 2.13 or later. That needs gtk 0.19,
which `gtk-layer-shell 0.8.2` (unmaintained, used by the Linux pet window) does
not support.

Regression: `apps/hamnava-desktop/src-tauri/tests/handle_race.rs` (Windows).