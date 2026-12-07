# Vendored gpui-pre-windows 0.3.15

A copy of `gpui-pre-windows` 0.3.15 from crates.io (a snapshot of
zed@a36d4850f3c087bfef8a3552e2e15d72d97efdf4, Apache-2.0, see `LICENSE-APACHE`),
used through `[patch.crates-io]` in the workspace `Cargo.toml`.

## The change

### Open-dialog file types

GPUI's `PathPromptOptions` has no file-type filter, so `src/open_filters.rs` adds a
thread-local side channel: the app calls `gpui_windows::set_next_open_filters` with
(label, patterns) pairs just before `prompt_for_paths`, and `prompt_for_paths`
(`src/platform.rs`) takes them on the main thread and hands them to `file_open_dialog`,
which calls `SetFileTypes` and preselects the first with `SetFileTypeIndex(1)`. A folder
pick ignores them; with none set the dialog behaves as upstream.

## Re-syncing

Copy the new upstream version from `~/.cargo/registry/src/*/gpui-pre-windows-<ver>`,
delete `.cargo-ok`, `Cargo.toml.orig` and `Cargo.lock`, reapply the change above and
update the version in `crates/tf2tools-app/tests/vendor_patch.rs`. Drop this directory
and the patch entry once upstream's `PathPromptOptions` carries file filters.
