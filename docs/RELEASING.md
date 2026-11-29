# Releasing

Releases are built and published by GitHub Actions ([.github/workflows/release.yml](../.github/workflows/release.yml)) when a version tag is pushed. Nobody uploads binaries by hand.

## Steps

1. **Bump the version** in `Cargo.toml` (`[workspace.package] version`) on a branch, for example `0.3.0`. Run `cargo check` so `Cargo.lock` picks it up, and merge the pull request.
2. **Tag `main`** with the same version, prefixed with `v`:

   ```powershell
   git checkout main
   git pull
   git tag v0.3.0
   git push origin v0.3.0
   ```

3. **Wait for the Release workflow** (Actions tab, about 10 minutes). It:
   - stops if the tag doesn't match the version in `Cargo.toml`
   - runs the tests
   - builds `OpenMode.exe` and `om.exe` in release mode
   - zips them with `LICENSE` and `README.md` as `OpenMode-v0.3.0-windows-x64.zip`, plus a `.sha256` checksum file
   - creates the GitHub release with notes generated from the merged pull requests, and attaches both files

A tag with a suffix, such as `v0.3.0-beta.1`, is published as a pre-release.

## If it fails

Fix the problem on a branch and merge it. Then delete the tag and push it again:

```powershell
git tag -d v0.3.0
git push origin :refs/tags/v0.3.0
```

If the workflow had already created the release, delete that release on GitHub first.

## Versions

OpenMode follows [Semantic Versioning](https://semver.org/). Before 1.0, a minor version (0.**3**.0) can change settings or behaviour; a patch version (0.3.**1**) only fixes bugs. The roadmap's milestones map to versions: M4 is v0.1, M7 is v0.2, M8 is v0.3.
