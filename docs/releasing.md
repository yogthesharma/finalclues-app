# Releasing FinalClues

This document describes how macOS and Windows releases of the FinalClues
desktop client are built and published, and how to configure the CI secrets and
variables.

> **Platforms.** The pipeline builds and publishes macOS (`arm64` and `x64`)
> tarballs and a `windows-x64` zip, and `finalclues update` installs either
> format.

## Overview

A release is triggered by pushing a tag that starts with `v`, for example:

```sh
git tag v0.2.0
git push origin v0.2.0
```

`.github/workflows/release.yml` then:

1. **build** — on `macos-latest` (arm64) for both architectures (arm64
   natively, x64 cross-built by adding the `x86_64-apple-darwin` Rust target
   and passing `--target`), the two legs in parallel:
   - fails early when the tag version (`v1.2.3` → `1.2.3`) does not match the
     version in `Cargo.toml` and `crates/foxai-app/tauri.conf.json`;
   - installs Rust stable and `tauri-cli` (cached per architecture between
     runs);
   - imports a self-signed code-signing certificate into a temporary keychain
     when the secrets are set, and deletes it in an `always()` cleanup step;
   - runs `scripts/package-macos.sh <version> <arch>`;
   - uploads the tarball and its `.sha256` as a workflow artifact.
2. **windows** — on `windows-latest`, after the macOS legs: builds and packages
   `scripts/package-windows.ps1 <version>` and uploads
   `finalclues-<version>-windows-x64.zip` and its `.sha256`.
3. **publish** — on `ubuntu-latest`:
   - downloads all artifacts into `dist/`;
   - runs `scripts/make-latest-json.sh <version> <base_url> dist`;
   - uploads `releases/<version>/*` and `releases/latest.json` to Cloudflare R2
     (the manifest with `Cache-Control: no-cache`);
   - creates a GitHub Release with the tarballs and their `.sha256` files
     attached (or uploads them with `--clobber` when the release already
     exists).

The website's `install.sh` and `finalclues update` both read
`<DOWNLOAD_BASE_URL>/releases/latest.json`.

The build job uses a per-tag, per-arch `concurrency` group
(`release-build-<ref>-<arch>`), so re-pushing one tag does not start it twice
while the two arches and different tags still build in parallel. The publish
job uses a single `release-publish` group (with `cancel-in-progress: false`) so
two releases cannot race on `releases/latest.json`. The GitHub Release step is
idempotent: it creates the release, or uploads the tarballs and `.sha256` files
with `--clobber` if it already exists. Every third-party action is pinned to a
full commit SHA (with the human-readable version in a comment), because the
publish job holds signing and R2 credentials.

`crates/foxai-app/tauri.conf.json` sets `productName` to `FinalClues` (so the bundle
is `FinalClues.app` without a rename), `identifier` to `com.finalclues.app`, and
`bundle.macOS.minimumSystemVersion` to `12.0`.

## Scripts

Both scripts are `bash` with `set -euo pipefail` and are `shellcheck`-clean.
`.github/workflows/ci.yml` runs `shellcheck` on them and a smoke test that
generates `latest.json` from fixture tarballs and checks the JSON with `jq`.

### `scripts/package-macos.sh <version> <arch>`

`<version>` has no leading `v` (`0.2.0`); `<arch>` is `arm64` or `x64`. It:

- builds `finalclues` for `aarch64-apple-darwin` / `x86_64-apple-darwin`;
- builds `FinalClues.app` with `cargo tauri build --bundles app --target <triple>`,
  run from `crates/foxai-app` so tauri-cli finds `tauri.conf.json` (the
  workspace target directory stays at the repository root);
- builds the Swift audio helper for the target architecture and copies it to
  `FinalClues.app/Contents/MacOS/finalclues-audio-tap`. Both arches target macOS 14.2
  because the helper uses the 14.2 Core Audio process-tap API, which does not
  compile with a lower deployment target;
- signs `FinalClues.app` and `finalclues` with `MACOS_SIGN_IDENTITY` when it is set,
  otherwise ad-hoc signs (`--sign -`). Ad-hoc signing is fine for the supported
  flow: users launch through the `fclues` CLI, so macOS attributes Screen
  Recording and Microphone permissions to their terminal app and those survive
  updates. Launching `FinalClues.app` directly (Finder/`open`) would instead
  attribute the permissions to the app itself, and those reset on every
  ad-hoc-signed update;
- writes `dist/finalclues-<version>-macos-<arch>.tar.gz` (containing `finalclues`,
  the `fclues` symlink and `FinalClues.app` at the archive root) and
  `dist/....sha256`.

If `tauri-cli` is missing it prints how to install it
(`cargo install tauri-cli --locked`) and exits.

Run it locally with:

```sh
scripts/package-macos.sh 0.2.0 arm64
```

### `scripts/make-latest-json.sh <version> <base_url> <dist_dir>`

Writes `dist/latest.json` in exactly this shape (this is what the website's
`install.sh` parses):

```json
{"version": "0.1.0", "released_at": "2026-01-01T00:00:00Z", "platforms": {"macos-arm64": {"url": "<base_url>/releases/<version>/finalclues-<version>-macos-arm64.tar.gz", "sha256": "<hex>"}, "macos-x64": {"url": "...", "sha256": "<hex>"}}}
```

Only platforms whose archive (macOS `.tar.gz`, Windows `.zip`) exists in
`<dist_dir>` are included. A trailing slash on `<base_url>` is ignored.

## Secrets and variables

Configure these under **Settings → Secrets and variables → Actions**.

### Secrets

| Secret | Purpose |
|---|---|
| `MACOS_CERT_P12_BASE64` | Base64 of the code-signing certificate `.p12`. When absent the build is ad-hoc signed. |
| `MACOS_CERT_PASSWORD` | Password used when exporting the `.p12`. |
| `MACOS_SIGN_IDENTITY` | The `codesign` identity name, for example `FinalClues Self-Signed`. Passed to `package-macos.sh` as `MACOS_SIGN_IDENTITY`. |
| `R2_ACCOUNT_ID` | Cloudflare R2 account id; the S3 endpoint is `https://<R2_ACCOUNT_ID>.r2.cloudflarestorage.com`. |
| `R2_ACCESS_KEY_ID` | R2 S3 API access key id. |
| `R2_SECRET_ACCESS_KEY` | R2 S3 API secret access key. |

`GITHUB_TOKEN` is provided automatically and is used to create the GitHub
Release.

### Variables

| Variable | Purpose |
|---|---|
| `DOWNLOAD_BASE_URL` | Public base URL that serves the release files, for example `https://dl.finalclues.com`. It is embedded in `latest.json` and must match `account.download_url` on installed clients. |
| `R2_BUCKET` | R2 bucket that holds `releases/`. |

### Creating the self-signed code-signing certificate

A self-signed certificate gives the app bundle a stable code identity across
updates, so macOS keeps permissions granted to `FinalClues.app` itself when it
is launched directly. This is **not** needed for the supported `fclues start`
flow, where the permissions belong to the terminal app, and it is **not**
trusted by Gatekeeper on other machines. Replace it with a Developer ID
certificate before a public release.

1. Open **Keychain Access**.
2. **Keychain Access → Certificate Assistant → Create a Certificate…**
3. Name it (for example `FinalClues Self-Signed`), choose **Code Signing** as the
   certificate type, and create it in the **login** keychain.
4. Select the new certificate, then **File → Export Items…**, choose the
   `.p12` format and set a password.
5. Base64-encode the `.p12` and store it as `MACOS_CERT_P12_BASE64`:

   ```sh
   base64 -i certificate.p12 | pbcopy   # paste into the secret
   # or: base64 -i certificate.p12 > cert.b64
   ```

6. Store the export password as `MACOS_CERT_PASSWORD` and the certificate's
   common name as `MACOS_SIGN_IDENTITY`.

The workflow imports the certificate into a temporary keychain, adds it to the
user keychain search list so `codesign` can find the identity, deletes the
temporary `.p12`, and removes the temporary keychain in an `always()` cleanup
step.

## R2 layout

```
releases/latest.json                     # Cache-Control: no-cache
releases/<version>/finalclues-<version>-macos-arm64.tar.gz
releases/<version>/finalclues-<version>-macos-arm64.tar.gz.sha256
releases/<version>/finalclues-<version>-macos-x64.tar.gz
releases/<version>/finalclues-<version>-macos-x64.tar.gz.sha256
```

`latest.json` always points at the newest release's tarballs, so the download
base URL is stable.

## Client update

`finalclues update` (see the README) fetches `<account.download_url>/releases/latest.json`,
compares it with the running version using semver, downloads and verifies the
platform archive's SHA-256 (`.tar.gz` on macOS, `.zip` on Windows), then stops
the app, installs the new files and restarts the app if it had been running. On
macOS it replaces the `finalclues` binary and `~/Applications/FinalClues.app` and
refreshes the `fclues` symlink; on Windows it replaces `finalclues.exe`,
`fclues.exe` and `foxai-app.exe` in place.
`finalclues update --check` only reports whether a newer version exists.

Set `account.download_url` to the same value as `DOWNLOAD_BASE_URL` before
shipping a build, so installed clients find the manifest.
