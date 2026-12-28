# Releasing TF2Tools

The maintainer's checklist for tagging, signing and publishing a release. Pushing a tag runs `.github/workflows/release.yml`, which builds the Linux packages and the Windows installer, signs `tf2tools-update.json` and stops at a draft release. Nothing is published until the maintainer publishes the draft.

## The release jobs

Building and signing run in separate jobs, so no dependency's build script ever runs next to the signing key, and no release job restores a cache.

| Job | Runs | Secrets and permissions |
| --- | --- | --- |
| `gate` | `scripts/check-trailers.sh HEAD` and `make check` | none, read-only |
| `linux`, `windows` | build the packages and upload them unsigned as the `linux-packages` and `windows-installer` artifacts | none, read-only |
| `changes` | asks GitHub to generate the notes since the last published stable release and uploads them as `generated-notes`; it runs no repo code or scripts | no secrets; `contents: write`, which generate-notes needs and nothing else uses |
| `manifest` | checks the tag against `Cargo.toml`, dumps the published releases with `gh` in a step of its own, lists the issues each pull request closed with `scripts/release-issues.sh` in another such step, then renders the release page from the result and the tag's intro and runs `make_manifest notes` over that dump to write `notes.json` with no token in reach, then runs `make_manifest manifest --notes-file`, which writes `tf2tools-update.json` unsigned; uploaded as `update-manifest`, `update-notes` and `release-page` | no secrets; read-only, with `issues: read` and `pull-requests: read` for the lists |
| `sign` (v* tags only) | downloads the build and manifest artifacts, signs the manifest with the prebuilt minisign 0.12 CLI (pinned by sha256; nothing is compiled), checks it against `UPDATE_PUBLIC_KEYS` and checks `notes.json` against it and against the 49152-byte cap, adds the copies and `SHA256SUMS`, attests every release file with `actions/attest` and creates the draft | the `release` environment's two signing secrets; `contents: write`, `id-token: write`, `attestations: write`, `artifact-metadata: write` |

The `sign` job is the only one bound to `environment: release`, which is limited to `v*` tags and waits for the maintainer's approval before it starts.

Every step marked **(maintainer)** pushes, tags, publishes or handles the real signing key. Only the maintainer does those.

## Once, before the first release

### 1. Generate the signing key (maintainer)

Use the minisign CLI on a trusted machine:

```sh
minisign -G -p tf2tools-update.pub -s tf2tools-update.key
```

Give it a strong password when it asks. Never pass `-W`: an unencrypted key is refused by `make_manifest sign`, and the workflow needs the password secret anyway.

Keep `tf2tools-update.key` and its password offline (a password manager plus an offline backup). Neither ever goes into the repository.

### 2. Put the public key in the app (maintainer)

The second line of `tf2tools-update.pub` is the base64 public key (a `.pub` from `cargo packager signer generate` is base64-wrapped as a whole; decode it first). Put it in the first slot of `UPDATE_PUBLIC_KEYS` in `crates/tf2tools-core/src/update/keys.rs`:

```rust
pub const UPDATE_PUBLIC_KEYS: &[&str] = &["RW...the second line of tf2tools-update.pub..."];
```

Commit it (`feat(update): add the release signing key`). Every build from then on trusts manifests signed with this key.

### 3. Store the two secrets in the `release` environment (maintainer)

The `sign` job's signing step reads two secrets of the `release` environment, named as in the maintainer's other cargo-packager projects, writes the key to a private temporary file and pipes the password to `minisign -S`. It refuses a key that is not password-protected. They are environment secrets, never repository secrets: any workflow on any pushed branch can read a repository secret.

- `CARGO_PACKAGER_SIGN_PRIVATE_KEY`: the key file exactly as written, either the two-line minisign text or the single base64 line that `cargo packager signer generate` writes.
- `CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD`: the key's password.

Set them with the GitHub CLI or on the repository's Settings page under Environments, `release`:

```sh
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY --env release < tf2tools-update.key
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD --env release   # prompts for the value
```

The `release` environment allows only `v*` tags and names the maintainer as required reviewer.

### 4. Dry-run the real key locally (maintainer)

This proves the key file, its password and the compiled-in slot agree before CI ever sees them, the same way the `manifest` and `sign` jobs do: `make_manifest` writes the notes and the manifest, the minisign CLI signs it, and `make_manifest` checks both.

```sh
make package
packages=${CARGO_TARGET_DIR:-target}/packages
mkdir -p <scratch>/releases
gh release list --exclude-drafts --limit 100 --json tagName --jq '.[].tagName' | while read -r name; do
  gh release view "$name" --json tagName,body,publishedAt,isPrerelease,isDraft > "<scratch>/releases/$name.json" < /dev/null
done
scripts/release-notes.sh v<version> packaging/release-notes.md - < /dev/null > <scratch>/release-page.md
cargo run -p tf2tools-core --example make_manifest -- notes --releases <scratch>/releases --page <scratch>/release-page.md --version <version> --out "$packages/notes.json"
cargo run -p tf2tools-core --example make_manifest -- manifest --dir "$packages" --version <version> --notes-file "$packages/notes.json"
minisign -S -s tf2tools-update.key -m "$packages/tf2tools-update.json"   # prompts for the password
cargo run -p tf2tools-core --example make_manifest -- verify --dir "$packages"
```

`<version>` is the workspace version in `Cargo.toml` (`[workspace.package]`). Run `verify` without `--key`, so it checks against `UPDATE_PUBLIC_KEYS`; it must print `signature ok` and `notes: notes.json matches`. `make package` writes to `$CARGO_TARGET_DIR/packages` when `CARGO_TARGET_DIR` is set and to `target/packages` otherwise (Makefile `PACKAGES`), hence `$packages`. Delete the generated `tf2tools-update.json`, `.minisig` and `notes.json` from it afterwards, and the scratch dir.

### 5. Watch an old AppImage update itself (maintainer)

An automated run inside gpui-pilot showed that an AppImage finds, downloads, verifies and swaps in a newer one, but the pilot's sandbox killed the relauncher, so it could not show that the relaunch after the swap opens the new window. Check that by hand once, outside any sandbox:

1. Build two AppImages, an OLD one at the current version and a NEW one with the workspace version bumped (a scratch worktree works for the NEW one). Build each with `cargo build --release --locked -p tf2tools-app --bin tf2tools --features update-test-key` with `TF2TOOLS_RELEASE_BUILD` unset, then `NO_STRIP=1 cargo packager --release`. Never ship these builds.
2. Make a throwaway key with `cargo run -p tf2tools-core --example make_manifest -- keygen --dir <scratch>/key` (with a throwaway `TF2TOOLS_MINISIGN_PASSWORD` set; it writes `minisign.key` and `minisign.pub` and prints the public key). Sign the NEW AppImage with that key, which `sign` reads only from the environment:

   ```sh
   TF2TOOLS_MINISIGN_KEY="$(cat <scratch>/key/minisign.key)" TF2TOOLS_MINISIGN_PASSWORD=<throwaway password> \
     cargo run -p tf2tools-core --example make_manifest -- sign --dir <scratch>/new --version <new> --base http://127.0.0.1:8765
   ```

   Lay the signed files out under `<scratch>/feed/PhongGuy/TF2Tools/releases/download/v<new>/` and `<scratch>/feed/PhongGuy/TF2Tools/releases/latest/download/`, then serve the feed with `python3 -m http.server 8765 --bind 127.0.0.1` from `<scratch>/feed`.
3. Start the OLD AppImage from a terminal with scratch data dirs and the dead-proxy environment, so it touches neither your real library nor the real store hosts:

   ```sh
   (
   export XDG_DATA_HOME=<scratch>/data XDG_CONFIG_HOME=<scratch>/config XDG_CACHE_HOME=<scratch>/cache
   export HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9
   export http_proxy=$HTTP_PROXY https_proxy=$HTTPS_PROXY all_proxy=$ALL_PROXY
   export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
   TF2TOOLS_UPDATE_TEST_PUBKEY=<throwaway pub> TF2TOOLS_UPDATE_TEST_BASE=http://127.0.0.1:8765 \
     <scratch>/app/tf2tools_<old>_x86_64.AppImage
   )
   ```

   The parentheses run it in a subshell, so these variables do not leak into later steps.

4. Update through the banner and press Restart. The old window must close and a NEW window must open by itself, showing the new version in Settings. If no window opens within about ten seconds, do not release until the relaunch is fixed.
5. Delete the scratch dir, including the throwaway key.

Any rerun of this loopback test sets `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` (and their lowercase forms) to `http://127.0.0.1:9` with `NO_PROXY=127.0.0.1,localhost` from the first launch. Without them the app syncs the stores from the real hosts.

## Each release

1. Bump `version` under `[workspace.package]` in `Cargo.toml` and commit it. A prerelease looks like `6.0.0-alpha.1`.
2. Run the local checks from a clean tree:

   ```sh
   make gate
   make package-check
   scripts/test-deb-prerelease.sh
   scripts/check-trailers.sh
   ```

   `scripts/test-deb-prerelease.sh` uses podman or docker when the host has no `dpkg-deb`. `scripts/check-trailers.sh` checks every commit since the previous tag for AI credit, using the same `.github/scripts/attribution-lib.sh` as the PR attribution check.
3. **(maintainer)** Push the branch and merge it. Start the Release workflow by hand on `master` as a dry run and read its `release-page` artifact: a name that says too little is fixed in the pull request's own heading, `## <what is better now> (#<issue>)`, before the tag, since the notes are signed with it. Wait for a green CI run on the exact commit you will tag. The version bump starts one; if a later merge started none, run `gh workflow run ci.yml --ref master`.
4. **(maintainer)** Write the tag message to a file: the first line `TF2Tools <version>`, a blank line, then one or two sentences for players on what is new. Tag with it and push the tag:

   ```sh
   git tag -a v<version> -F <file>
   git push origin v<version>
   ```

   The intro becomes the first paragraph of the release page and the intro of this release's entry in `notes.json`, which the app shows with the update. The tag must match the workspace version; the `manifest` job fails early when it does not.
5. **(maintainer)** Watch the Release run (`gh run watch` or the Actions tab). It runs `gate`, then `linux`, `windows` and `changes` side by side, then `manifest`, then waits at `sign` for approval.
6. **(maintainer)** Approve the `release` environment: on the run's page, click "Review deployments", tick `release` and approve. Only then does `sign` receive the signing key. It signs the manifest, checks that the manifest names this tag's exact `notes.json` URL and that `notes.json` matches the size and sha256 it gives and is at most 49152 bytes, adds the unversioned copies and `SHA256SUMS`, attests every release file and calls `gh release create --draft` with the release page the `manifest` job wrote.
7. **(maintainer)** Review the draft:
   - The assets are the AppImage, the deb, `TF2Tools.exe`, `tf2tools-update.json`, `tf2tools-update.json.minisig` and `notes.json`, plus the unversioned copies `tf2tools-windows-setup.exe`, `tf2tools-linux-x86_64.AppImage` and `tf2tools-linux-amd64.deb`, and `SHA256SUMS`, which covers every other file. In a folder holding the downloads, `sha256sum -c --ignore-missing SHA256SUMS` must print `OK` for each.
   - Download `TF2Tools.exe` on a Windows PC, install it and check it opens and finds TF2 before publishing.
   - Download the manifest and its signature and check them: `minisign -Vm tf2tools-update.json -p tf2tools-update.pub`.
   - Check the build attestation of a download: `gh attestation verify TF2Tools.exe --repo PhongGuy/TF2Tools`. The release notes tell players the same.
   - A prerelease deb's Version uses `~`, such as `6.0.0~alpha.1`, so it sorts before `6.0.0`: `dpkg-deb -f tf2tools_<version>_amd64.deb Version`.
   - A tag with `-` in it is marked as a prerelease.
8. **(maintainer)** Read through the draft body. The intro at the top comes from the tag annotation. Reword or drop any What's Changed bullet a player would not understand, and keep the ` #<number>` at the end of a nested issue line, since the next release reads the published page again. Editing the draft changes the release page only, since this release's `notes.json` is already signed; the edited body reaches the app with the next release's `notes.json`.
9. **(maintainer)** Publish.

## Facts to keep in mind

- **Prereleases never reach the in-app updater.** The updater reads `releases/latest`, which skips prereleases, so the update feed starts with the first stable release.
- **`TF2Tools.exe` is a fixed name.** Every v4 client downloads `TF2Tools.exe` from the latest release, and the manifest's `windows-x86_64-nsis` entry points at it. The `windows` job renames cargo-packager's `tf2tools_<version>_x64-setup.exe` to it; the `manifest` job fails when it is missing from `dist`, and the `sign` job when it is missing from the verified manifest.
- **The unversioned copies are fixed names too.** The README's Linux download points at `releases/latest/download/tf2tools-linux-x86_64.AppImage`. The manifest never names the copies; it points at the versioned files.
- **A bad published release is fixed by a higher version, never by deleting it.** Clients may already hold its manifest.
- **A run started by hand from a branch is a dry run.** The `sign` job runs only for `refs/tags/v*`, so a `workflow_dispatch` from a branch stops after uploading the `linux-packages`, `windows-installer` and unsigned `update-manifest` workflow artifacts.
- **The release build has no update test seam.** The `linux` and `windows` jobs set `TF2TOOLS_RELEASE_BUILD`, and the `update-test-key` feature refuses to compile with it set.
- **The trailer gate covers every commit since the previous tag.** The `gate` job runs `scripts/check-trailers.sh HEAD`, which fails on any commit in that range that credits an AI agent (an AI or bot `Co-authored-by:`, a session trailer, a "Generated with" footer, the Anthropic noreply address or the robot emoji); a human `Co-authored-by: Name <email>` passes. It must print `trailers OK`. Every PR also runs `.github/workflows/attribution.yml`, which applies the same library to the PR title, body and commits.
- **The packages bundle Valve assets.** The bundled crosshair VTFs, VMTs and PNGs and the weapon icons ship in every package, and the weapon scripts are compiled into `crates/tf2tools-core/src/weapons.rs`. Their licensing is the maintainer's call before the repository and its releases go public.

## The Windows installer

The `windows` job runs on `windows-2025` in Git for Windows' bash. It builds `tf2tools.exe` for the MSVC target with `AWS_LC_SYS_PREBUILT_NASM=1`, packages it with `cargo packager --formats nsis` (cargo-packager downloads NSIS itself), renames the installer to `TF2Tools.exe`, checks the exe carries the icon and uploads only `TF2Tools.exe`. It holds no secrets; the manifest that the `sign` job signs pins the installer by sha256.

Locally, `scripts/check-windows.sh lint` and `scripts/check-windows.sh build` cross-check the gnu target in a container. The MSVC build is only ever seen in CI, so the first runs may fail in ways the local check cannot show:

- **The MSVC link.** gpui's manifest and the icon are two resource objects; the gnu link handles both, MSVC is assumed to.
- **Tests on Windows.** `ci.yml`'s `windows` job is the first run of the test suite, gpui's test platform included, on Windows. Fix each failure in its own commit that says why a test is gated or changed.
- **Git Bash tools.** The job uses `cygpath -m` and `grep -a` from Git for Windows' bash, assumed present on the runner image.

Before the first stable release, and again for any release that touches the installer or updater (maintainer):

1. Start `release.yml` by hand from the branch; it stops before the draft. Download the `windows-installer` artifact.
2. On a real Windows PC, run `TF2Tools.exe`. Expect "Windows protected your PC"; click "More info", then "Run anyway". It installs for the current user without an admin prompt.
3. Check the Start menu entry has the TF2Tools icon, the app opens, finds TF2 and its `tf/custom`, and installs a HUD.
4. Once a newer release is published, check the banner's update runs the installer, the app closes, and the new version opens.

v6 installs next to v4 in its own folder. Known and accepted: two Start menu entries, v6 replaces the desktop `TF2Tools.lnk`, and the v6 installer's running-app check also closes or asks about a running v4 window.

**Open decision (maintainer):** buy Authenticode code signing, or keep shipping unsigned with the "Windows protected your PC" step the release page explains. Decide before the first stable release.

## Key rotation (maintainer)

The updater reads only `releases/latest`, so a client that skips a release jumps straight to the newest one. A client that has never seen the new public key cannot verify a manifest signed with it, refuses the update and is stranded.

1. Generate the new key as in step 1 and put its public key in the second slot of `UPDATE_PUBLIC_KEYS`. Release that build (call it release N) signed with the old key, so clients learn the new key first.
2. Keep signing with the old key for several releases or a long period after N, so most clients pass through a build that trusts the new key.
3. Then replace both secrets in the `release` environment with the new key and password and sign the next release with the new key. Clients older than N can no longer update in the app; they must download the new version from the Releases page by hand. Say so in that release's notes.
4. One release after the switch, drop the old key's slot.

If the old key is compromised, that wait is not possible: switch to the new key at once, and everyone older than N reinstalls by hand from the Releases page.

## Writing release notes

The release page is for players, not developers. The fixed text lives in `packaging/release-notes.md`. The `changes` job asks GitHub to generate the notes for the tag (`gh api repos/PhongGuy/TF2Tools/releases/generate-notes` with the last published stable release as `previous_tag_name`), which lists every merged PR since that tag grouped by its label as `.github/release.yml` says: New features (`feature`), Fixes (`bug`), Usability and accessibility, Performance, then Other changes; PRs labelled `chore`, `ci` or `dependencies`, and Dependabot's, are left out. In the `manifest` job, `scripts/release-notes.sh <tag> packaging/release-notes.md <generated> [intro]` then fills in the version and replaces the `{changes}` line with that generated body (a file, or `-` for stdin), minus GitHub's own What's Changed heading, so the list and the Full Changelog link sit inside the template. With no PR listed it writes "Small fixes and improvements." The optional intro file replaces the template's leading comment; the job takes it from the tag annotation.

To preview the notes before tagging, run the same two steps by hand with `-f tag_name=<new tag> -f target_commitish=master`.

Since the bullets are PR titles, and the label decides the section, a PR's title should already read well to a player and its label should match its issue's.

- Use player words and say what changed in play terms ("Crosshairs now show a preview for every weapon").
- No commands, no file paths, no crate or library names.
- Keep it short: a few bullet points.
