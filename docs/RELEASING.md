# Releasing Windows Utils

This guide is for Tyler. It covers the one-time updater signing setup, then the steps that publish a signed GitHub Release the installed app can consume.

The updater public key is safe to commit. The private key and its password must never be committed. Store them in a password manager and in GitHub Actions secrets.

Until the public key is pasted into `src-tauri/tauri.conf.json`, the desktop app compiles and runs, and **Check for updates** reports that signing setup is still pending.

## 1. Generate a Tauri signing keypair

On a trusted machine, from the repository root:

```powershell
npx tauri signer generate -w $env:USERPROFILE\.tauri\windows-utils.key
```

The CLI writes:

- `%USERPROFILE%\.tauri\windows-utils.key` — private key
- `%USERPROFILE%\.tauri\windows-utils.key.pub` — public key

It also prints the public key and asks for an optional password. Use a password. If you lose the private key, already-installed copies of Windows Utils cannot accept future updates.

`npx tauri signer generate` is the same command as `npm run tauri signer generate -- -w ...`.

## 2. Put the public key in the app and the private key in GitHub

1. Open `%USERPROFILE%\.tauri\windows-utils.key.pub` and copy the entire public key contents, not the file path.
2. In `src-tauri/tauri.conf.json`, replace the placeholder:

   ```json
   "pubkey": "REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY"
   ```

   with the generated public key string.
3. Commit that public-key change to `main`.
4. In the GitHub repository, open **Settings → Secrets and variables → Actions** and add:
   - `TAURI_SIGNING_PRIVATE_KEY` — the full contents of `windows-utils.key`
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` — the password chosen during generation

The release workflow refuses to publish if either secret is missing or if the placeholder pubkey is still in `tauri.conf.json`.

## 3. Bump versions and publish a release

Keep these four values identical, without the leading `v`:

- `package.json` → `"version"`
- `Cargo.toml` → `[workspace.package] version`
- `src-tauri/Cargo.toml` → inherits the workspace version
- `src-tauri/tauri.conf.json` → `"version"`

For the first release those files should already read `0.1.0`. After they match, merge the version bump to `main`. `.github/workflows/release.yml` also starts when you push a `v*.*.*` tag, or when you run **Release** from the Actions tab.

On a `main` push, the workflow reads `version` from `src-tauri/tauri.conf.json` and forms `v<version>`. If that tag already exists on `origin`, the run skips the Windows build. If the tag is missing, the workflow verifies the version fields, creates and pushes the tag, then builds and publishes in the same run.

Pushing a `v*.*.*` tag, or creating that tag from a `main` version bump, starts the publish job. The workflow:

1. Confirms the tag matches `package.json`, the workspace/`src-tauri` Cargo version, and `tauri.conf.json`
2. Builds NSIS (`.exe`) and MSI installers on `windows-latest`
3. Signs updater artifacts with `TAURI_SIGNING_PRIVATE_KEY`
4. Publishes a GitHub Release that includes the installers, `.sig` files, and `latest.json`

To push the tag yourself:

```powershell
git checkout main
git pull origin main
git tag v0.1.0
git push origin v0.1.0
```

To publish from the Actions tab, open **Release** and choose **Run workflow**. Leave the tag input empty to publish `v` plus the current `package.json` version, or type a tag such as `v0.1.0`.

Prerelease tags such as `v0.2.0-beta.1` are published as GitHub prereleases. The in-app **Preview** channel can see those builds; **Stable** follows `/releases/latest`.

## 4. Verify an in-app update from GitHub Releases

1. Install the previous version from its GitHub Release (for the first check, install `v0.1.0`).
2. Bump every version field and merge to `main`, or publish a newer tag such as `v0.1.1`.
3. Launch the older installed app.
4. Open **About** or **Dashboard** and choose **Check for updates**.
5. Confirm the banner shows the new version and release notes.
6. Choose **Install & Restart**. The updater downloads the signed artifact, verifies the signature, installs, and relaunches.
7. Confirm **About** reports the new version and that Settings still has your previous theme, devices, and update preferences. Those values live in `%APPDATA%\WindowsUtils\settings.db` and are not replaced by the installer.

If the machine is offline, or if no release has been published yet, the app shows a calm status message and keeps running.

## What the installed app reads

Stable channel:

```
https://github.com/tyler3497/windows-utils/releases/latest/download/latest.json
```

The updater requires a valid signature that matches the public key in `tauri.conf.json`. Unsigned or mismatched artifacts are rejected, and a failed download leaves the current install and SQLite settings unchanged.

## `v0.1.0` checklist

Use this list for the first public build. Hardware checks live in [TODO.md](TODO.md).

1. Generate the signing keypair and store the private key plus password in a password manager.
2. Commit the public key in `src-tauri/tauri.conf.json`.
3. Add the two GitHub Actions secrets listed above.
4. Confirm every version field is `0.1.0`.
5. Push the `v0.1.0` tag and wait for the Release workflow.
6. Download the NSIS or MSI installer from the GitHub Release and install it on a Windows 10/11 PC.
7. Launch the installed app and confirm Dashboard, Audio Switcher, YouTube Player, Settings, About, tray, and theme switching.
8. Confirm **Check for updates** reports a configured updater once `latest.json` is published.
9. Keep `%APPDATA%\WindowsUtils\settings.db` in mind: upgrades must leave that file in place.

Until step 2 is done, local and CI builds still succeed, and the in-app updater stays in the documented unconfigured state.
