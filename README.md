# Oxide

A small suite of Windows desktop apps written in [Rust](https://www.rust-lang.org)
with [GPUI](https://www.gpui.rs) and gpui-component. Each app is independent,
keeps its data on your machine, and can be built from this repository.

| App | What it does |
|---|---|
| <img src="oxide-post/resources/icon.png" width="48" alt="Oxide Post icon"> **[Oxide Post](oxide-post/README.md)** | Send HTTP requests, organise them in collections, and switch between environments. |
| <img src="oxide-mail/resources/icon.png" width="48" alt="Oxide Mail icon"> **[Oxide Mail](oxide-mail/README.md)** | Read and send mail over IMAP/SMTP with several accounts and provider presets. |
| <img src="oxide-board/resources/icon.png" width="48" alt="Oxide Board icon"> **[Oxide Board](oxide-board/README.md)** | Plan work on kanban boards, with a separate set of boards for every workspace. |
| <img src="oxide-hub/resources/icon.png" width="48" alt="Oxide Hub icon"> **[Oxide Hub](oxide-hub/README.md)** | A store for the suite: install, update and launch the apps from a release catalog. |

Oxide Post, Oxide Mail and Oxide Board let you customise how the app looks: pick Dark, Light, System or one of the extra palettes, or build your own theme with a tinted window chrome, a coloured workspace/stage and a soft gradient background, plus a desktop window material. Oxide Post and Oxide Board keep the look per workspace; Oxide Mail keeps it per account.

The suite used to be called Go Things and was written in Go. The Rust apps
copy the data of the old Go builds on first start.

## Download

[Download the latest Oxide Hub installer](https://github.com/BryanVanWinnendael/Oxide/releases/latest/download/oxide-hub-setup-1.0.0-amd64.exe). The hub then installs and updates the other apps for you. See [all releases](https://github.com/BryanVanWinnendael/Oxide/releases/latest) for earlier versions.

## Screenshots

Every app ships dark and light captures. Oxide Hub switches between them
automatically when you change theme.

| App | Night | Day |
|---|---|---|
| Oxide Post | <img src="oxide-post/resources/preview1.png" width="360" alt="Oxide Post, dark"> | <img src="oxide-post/resources/preview-light1.png" width="360" alt="Oxide Post, light"> |
| Oxide Mail | <img src="oxide-mail/resources/preview1.png" width="360" alt="Oxide Mail, dark"> | <img src="oxide-mail/resources/preview-light1.png" width="360" alt="Oxide Mail, light"> |
| Oxide Board | <img src="oxide-board/resources/preview1.png" width="360" alt="Oxide Board, dark"> | <img src="oxide-board/resources/preview-light1.png" width="360" alt="Oxide Board, light"> |
| Oxide Hub | <img src="oxide-hub/resources/preview1.png" width="360" alt="Oxide Hub, dark"> | <img src="oxide-hub/resources/preview-light1.png" width="360" alt="Oxide Hub, light"> |

## Build everything

Requires stable Rust and [NSIS](https://nsis.sourceforge.io) on Windows. From
the repository root:

```powershell
.\build.ps1
```

This clears each app's old `build\` folder, runs every app's
`installer\build-installer.ps1` (a `cargo build --release` followed by NSIS),
and leaves each executable and Windows installer in
`<app>\build\windows-amd64\`. Build output is ignored by Git. To build one
app, run this from its folder:

```powershell
cargo run --release                 # build and start it
.\installer\build-installer.ps1     # build its installer
```

## Where things live

- `catalog.json` — the store catalog published in a GitHub release.
- `RELEASING.md` — how to publish installers, pictures and a new catalog.
- `STRUCTURE.md` — the shared `src/` + `assets/` + `installer/` + `resources/` layout.

Installed copies of Oxide Hub read the catalog from the latest GitHub release, not
from this working tree. See [RELEASING.md](RELEASING.md) before expecting a
catalog change to show up in an installed hub.
