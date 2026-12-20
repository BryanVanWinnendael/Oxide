# Releasing Oxide apps

Oxide Hub reads one file from the newest GitHub release:

`https://github.com/BryanVanWinnendael/Oxide/releases/latest/download/catalog.json`

Install it once. After that, publishing a new release is all it takes to add an app or ship an update. Oxide Hub itself ships only its own icon; it does **not** bundle other apps' installers or pictures.

## Where pictures live

Each app owns its pictures in its own folder in this repo:

```
oxide-post/resources/
  icon.png
  preview1.png
  preview2.png
  preview3.png
  preview-light1.png
  preview-light2.png
  preview-light3.png

oxide-mail/resources/
  (same files)

oxide-board/resources/
  (same files)
```

Use the same convention for every app: `icon.png` plus numbered `previewN.png` files. `preview1.png` is the featured/hero shot; the rest appear in the SCREENS gallery. A `preview-lightN.png` file is the same screen in Daylight mode; Oxide Hub shows it when the user picks Day (or Auto on a light desktop). Light files are optional — a catalog without them keeps using the dark pictures in both themes.

`catalog.json` points straight at those repository files with raw URLs such as:

`https://raw.githubusercontent.com/BryanVanWinnendael/Oxide/main/oxide-post/resources/preview1.png`

Each app also has `previewLight`, `heroLight` and `screenshotsLight` pointing at its `preview-lightN.png` files. Oxide Hub downloads both sets at once and only repaints when the theme changes.

Pictures are **not** release assets. Commit them to the repository and keep the paths in `catalog.json` in sync with the `resources` folders. The URLs use the `main` branch; if your default branch is named differently, update that part of each URL.

## What to attach to a release

Every release that should be "latest" must contain the full set of installers, because Oxide Hub resolves setup names against that one release:

- `catalog.json` — copy of the file at the root of this repository.
- One Windows setup per app, named exactly as the `setup` URL in the catalog, for example `oxide-post-setup-1.0.0-amd64.exe`. The release workflow builds and attaches it.
- `oxide-hub-setup-1.0.0-amd64.exe` if you want people to be able to install or reinstall the hub from the same release.

Build outputs stay out of Git. They are uploaded here, not committed.

## Publish an update or a new app

1. Bump the app's `version` in its `Cargo.toml` if it changed.
2. Put the app's pictures in `<app>/resources/` using the naming convention above.
3. Update `catalog.json`:
   - bump the app's `version` (it must match `version` in the app's `Cargo.toml`, which names the setup);
   - change `setup` to the new installer's asset name;
   - add or renumber `previewN.png` URLs if the pictures changed;
   - add a new object to `apps` for a new app and set `featured: true` if it should get a hero card;
   - update `updated`.
4. Commit and push to `main`.
5. Create a release branch named after the suite version and push it:

   ```
   git switch -c release/1.2.0
   git push -u origin release/1.2.0
   ```

   The **Release** workflow (`.github/workflows/release.yml`) then runs on a Windows runner. Only apps whose version changed are built: if an app's setup (`<app>-setup-<version>-amd64.exe`, version from its `Cargo.toml`) is already attached to the current latest release, it is copied from there. Every other app gets `cargo test`, `cargo build --release` and is packed with its `installer\<app>.nsi` (NSIS). The workflow then checks that every `setup` in `catalog.json` is present, creates the tag `v1.2.0` on that commit and publishes a normal (non-draft, latest) release `Oxide v1.2.0` with `catalog.json` and every `oxide-*-setup-*.exe` attached. GitHub's `latest` release is what Oxide Hub reads. If any step fails, nothing is published; push a fix to the same branch and it runs again. Pushing to the branch after a successful run replaces that release and moves its tag to the new commit.

Because unchanged apps are reused, code changes to an app only ship once you bump its version. To rebuild everything anyway, put `[build all]` in the message of the commit you push to the release branch.

To try a build without publishing, run the workflow by hand (Actions → Release → Run workflow) and pick `changed` or `all`; the setups are then attached to the run as the `oxide-setups` artifact.

The tag is the suite's release number; each app keeps its own version in its `Cargo.toml` and in `catalog.json`. A release can ship one updated app next to unchanged ones, because every release always carries the full set of setups.

Oxide Hub checks the catalog on launch. `Ctrl+R` in the hub forces another check. If GitHub cannot be reached, the hub keeps working with the built-in list and shows a Retry button; nothing is invented or downloaded in the background.

## Updating Oxide Hub itself

`catalog.json` has a small `hub` object with just its `version` and `setup` URL. Oxide Hub is **not** in the `apps` list, so it does not appear in the store or Library like the other apps. When `hub.version` is newer than the running hub, the store shows an Update banner; the setup closes the running hub before replacing its files, so the update finishes after the hub reopens.

To ship a hub update, bump these together:

1. `oxide-hub/Cargo.toml` — `version`, which names the setup.
2. `oxide-hub/src/core/catalog.rs` — `VERSION` and the built-in hub setup name, used to decide whether the catalog offers an update.
3. `catalog.json` — the `hub.version` and `hub.setup` URL.
4. `README.md` — the download link points at the hub setup's asset name.

Then push a `release/<version>` branch as above; the workflow builds and attaches the new `oxide-hub-setup-<version>-amd64.exe` with the catalog. A mismatch between these values makes the update either invisible or offered forever.

## Moving from Go Things

The suite was renamed from Go Things (Go apps) to Oxide (Rust apps); the repository URL stayed the same, so hubs installed from the old Go build keep fetching this catalog.

- The Oxide apps use new identifiers (`com.bryanvanwinnendael.oxide…`) and executables (`oxide-….exe`). Old Go installs keep their `com.bryanvanwinnendael.go…` uninstall keys, so a hub shows them as separate apps next to the Oxide ones; users uninstall the old Go apps (and the old Go Hub) themselves from Windows Settings.
- On first start, each Oxide app copies its data from the old Go app's `%APPDATA%` folder when it has no data of its own yet; the old folder is left untouched.

## Catalog rules

- `schemaVersion` must be `1`.
- Set `"featured": true` on each app that should appear in the large featured section at the top of the store. Apps without the flag still appear in ALL APPS. Marking more than one app shows more than one hero card.
- `id` is lowercase letters, digits and hyphens; it must be unique.
- `setup` must be an `https` URL to a Windows installer in the release.
- `preview`, `hero`, `icon` and each `screenshots` entry may be omitted, but if present they must be `https` raw URLs to that app's `resources/` folder in this repository.
- `accent` is optional and must look like `#10b981`.
- `hub` is optional and holds only `version` and an `https` `setup` URL; it is not an app in the `apps` list.
- `identifier` is the registry key the setup writes; `exe` is the installed program's filename. Keep both in sync with the app's NSIS script in `installer\`.

Installers are cached under `%LOCALAPPDATA%\Oxide Hub\downloads`, keyed by app id and version, so a reinstall does not download the same file twice.
