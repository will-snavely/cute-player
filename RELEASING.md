# Working on cute-player, and releasing it

## How work flows

- `main` always builds and passes its tests. Nothing is pushed to it
  directly.
- Each piece of work (a feature, a fix) gets its own branch from `main`,
  named for it: `inspector-tabs`, `fix-fade-curve`. Keep it to one thing.
- When it's ready, open a pull request into `main`. CI runs the tests on
  Linux and Windows, and builds the desktop app on both as the Release
  workflow would; merge when they pass. Delete the branch after.
  macOS is built only by the Release workflow (its runners are scarce):
  run that by hand to try a change there.
- Add a line to `CHANGELOG.md` under **Unreleased** in the same pull request,
  for anything a user would notice.

## Versions

[Semantic versioning](https://semver.org), `MAJOR.MINOR.PATCH`. While the
player is in alpha it stays at 0.x:

- **0.x.0**: a release with new features (or changes in how things work).
- **0.x.y**: fixes only.
- **1.0.0**: when the player is called stable.

Its version is its own: cute (the library and web editor) is released
separately. What ties them together is the show format's version (the
`cute:` key in a show file); each release's notes say which it reads.

A version is three plain numbers (no `-alpha` suffix): the Windows
installer can't take more.

## Cutting a release

1. Make sure `main` is green, and that **Unreleased** in `CHANGELOG.md`
   lists what's in it.
2. On a branch (`release-0.2.0`):
   - `scripts/set-version.sh 0.2.0` sets the version in every manifest and
     lock file.
   - In `CHANGELOG.md`, rename **Unreleased** to `[0.2.0] - YYYY-MM-DD`,
     add a fresh empty **Unreleased** above it, and update the links at
     the bottom.
   - Open a pull request and merge it.
3. Optionally, try the installers first: Actions > Release > Run workflow
   builds them without releasing (they're kept as the run's artifacts).
4. Tag the merged commit on `main` and push the tag:
   ```sh
   git switch main && git pull
   git tag -a v0.2.0 -m "cute player 0.2.0"
   git push origin v0.2.0
   ```
5. The Release workflow checks that the tag matches the manifests, builds
   the installers on Windows, macOS and Linux, and makes a **draft**
   GitHub Release with them and the version's notes. 0.x releases are
   marked pre-release.
6. Look over the draft on GitHub (Releases), then publish it.

If the workflow fails, fix it on `main` through a pull request, delete the
draft release and the tag (`git push origin :v0.2.0`, `git tag -d v0.2.0`),
and tag again.

The installers aren't signed yet, so Windows SmartScreen and macOS
Gatekeeper warn on first run.
