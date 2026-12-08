# Releasing

Releases are built and published by GitHub Actions ([.github/workflows/release.yml](../.github/workflows/release.yml)) when a version tag is pushed. Nobody uploads binaries by hand, and nobody bumps a version in a pull request: **the tag is the version**. `Cargo.toml` keeps the placeholder `0.0.0-dev`, which is what local and CI builds report.

## Steps

1. **Tag the commit on `main`** you want to release, with the version prefixed by `v`:

   ```powershell
   git checkout main
   git pull
   git tag v0.3.0
   git push origin v0.3.0
   ```

2. **Wait for the Release workflow** (Actions tab, about 10 minutes). It:
   - sets the version in the build from the tag (not committed), so the app's About page, `om`, and the installer show `0.3.0`
   - runs the tests
   - builds `OpenMode.exe` and `om.exe` in release mode
   - zips them with `LICENSE` and `README.md` as `OpenMode-v0.3.0-windows-x64.zip` (portable, no install)
   - builds the installer `OpenMode-v0.3.0-setup.exe` with Inno Setup ([installer/OpenMode.iss](../installer/OpenMode.iss))
   - copies both as `OpenMode-setup.exe` and `OpenMode-windows-x64.zip`, without the version, so the README's `releases/latest/download/…` links always get the newest release (pre-releases don't count as latest)
   - writes `SHA256SUMS.txt` with a checksum for each
   - creates the GitHub release with notes generated from the merged pull requests, and attaches all the files

A tag with a suffix, such as `v0.3.0-beta.1`, is published as a pre-release.

## The installer

- Installs for the current user into `%LOCALAPPDATA%\Programs\OpenMode`, with no admin prompt, and adds a Start menu shortcut.
- Offers "Start OpenMode with Windows" (on by default) and a desktop shortcut (off), and launches the app when it finishes.
- If OpenMode is running, it asks you to close it before replacing the files. Installing a newer version over an older one upgrades it in place.
- Uninstalling (Settings → Apps) removes the program, shortcuts and the "Start with Windows" entry. Profiles and settings in `%APPDATA%\OpenMode` are kept.
- It isn't code-signed yet, so Windows SmartScreen warns the first time someone runs it ("More info" → "Run anyway").

Every CI run also builds the installer, with a `-dev` version, and keeps it for 14 days under the run's **Artifacts**, so a change to the script can be tried before a release. To build it on your own PC, install [Inno Setup 6](https://jrsoftware.org/isinfo.php), build the release exes, then run `iscc /DAppVersion=0.3.0 installer\OpenMode.iss`.

## If it fails

Fix the problem on a branch and merge it. Then delete the tag and push it again:

```powershell
git tag -d v0.3.0
git push origin :refs/tags/v0.3.0
```

If the workflow had already created the release, delete that release on GitHub first.

## Versions

OpenMode follows [Semantic Versioning](https://semver.org/). Before 1.0, a minor version (0.**3**.0) can change settings or behaviour; a patch version (0.3.**1**) only fixes bugs. The roadmap's milestones map to versions: M4 is v0.1, M7 is v0.2, M8 is v0.3, M12 (the Razer keyboard) is v0.5.
