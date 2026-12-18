# Vendored gpui_platform_windows 0.3.0

A copy of `gpui_platform_windows` 0.3.0 from crates.io (published from
https://github.com/zed-industries/gpui at 531fd5df2f7fb9c6f8406f885c5254dfa5755ba9,
Apache-2.0, see `LICENSE-APACHE`), used through `[patch.crates-io]` in the workspace
`Cargo.toml`.

## The change

### Open-dialog file types

GPUI's `PathPromptOptions` has no file-type filter, so `src/open_filters.rs` adds a
thread-local side channel: the app calls `gpui_platform_windows::set_next_open_filters` with
(label, patterns) pairs just before `prompt_for_paths`, and `prompt_for_paths`
(`src/platform.rs`) takes them on the main thread and hands them to `file_open_dialog`,
which calls `SetFileTypes` and preselects the first with `SetFileTypeIndex(1)`. A folder
pick ignores them; with none set the dialog behaves as upstream.

## Re-syncing

Copy the new upstream version from `~/.cargo/registry/src/*/gpui_platform_windows-<ver>`,
delete `.cargo-ok`, `.cargo_vcs_info.json`, `Cargo.toml.orig` and `Cargo.lock`, reapply
the change above and update the version in `crates/tf2tools-app/tests/vendor_patch.rs`.
Drop this directory and the patch entry once upstream's `PathPromptOptions` carries file
filters.
