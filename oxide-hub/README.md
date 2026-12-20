# Oxide Hub

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Hub icon"></p>

The storefront for the Oxide suite. It shows what each app does, installs or
updates it from the newest GitHub release, and keeps a small library of what is
installed on this PC.

This is the Rust and [GPUI](https://www.gpui.rs) build of Oxide Hub, ported from the
earlier Go Hub. On first start it copies the old `%APPDATA%\go-hub` settings
into its own data folder (the old folder is left untouched).

## Features

- Catalog-driven store: featured app, suite list, version and setup size
- Install, update, uninstall, open and "show installed folder" actions
- Checks its own version against the catalog and offers an Oxide Hub update
- Detail pages with real screenshots, feature lists and install facts, and a
  full-size screenshot viewer
- Library of installed apps, driven by the Windows per-user uninstall keys
- Auto / Night / Day theme switch; store pictures switch with the theme
- Oxide Post and Oxide Mail each have their own theme editor — palettes, custom themes and window material — so their look is set inside those apps, not here
- Background catalog check with a Retry banner when GitHub cannot be reached

## Screenshots

| Screen | Night | Day |
|---|---|---|
| Store | <img src="resources/preview1.png" width="380" alt="Store, dark"> | <img src="resources/preview-light1.png" width="380" alt="Store, light"> |
| App detail | <img src="resources/preview2.png" width="380" alt="App detail, dark"> | <img src="resources/preview-light2.png" width="380" alt="App detail, light"> |
| Library | <img src="resources/preview3.png" width="380" alt="Library, dark"> | <img src="resources/preview-light3.png" width="380" alt="Library, light"> |

## Build and run

From this folder, with stable Rust on Windows:

```powershell
cargo run --release
```

`cargo test` runs the tests of the catalog, the remote checks, install and
registry logic, settings, state, theme and icons.

To build the installer into `build\windows-amd64`, with
[NSIS](https://nsis.sourceforge.io) installed (or the copy `mygo` downloads):

```powershell
.\installer\build-installer.ps1
```

## How updates work

Oxide Hub does **not** bundle the other apps' installers or pictures. It reads:

```
https://github.com/BryanVanWinnendael/Oxide/releases/latest/download/catalog.json
```

and downloads setups from the URLs in that file into
`%LOCALAPPDATA%\Oxide Hub\downloads\`, checking that each download really is a
Windows executable before running it. Pictures come straight from the
repository, so a `preview-lightN.png` only appears in the store after it has
been committed and the catalog has been attached to a release. See
[../RELEASING.md](../RELEASING.md).

If the catalog cannot be fetched, the hub still works from a built-in copy.
That copy is compiled into the binary, so rebuilding Oxide Hub is needed to
change it.

## Where data lives

The theme choice is in `%APPDATA%\Oxide Hub\settings.json`, and where the window
was in `window-state.json` beside it. Downloaded installers are cached under
`%LOCALAPPDATA%\Oxide Hub\downloads\`. For tests or a separate identity, point the
settings elsewhere:

```powershell
$env:OXIDE_HUB_DATA_DIR = "C:\temp\hub"
```

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Store, Library, About |
| `Ctrl+R` | Refresh the catalog and installed state together |
| `←` / `→` | Previous or next screenshot in the viewer |
| `Esc` | Close the screenshot viewer |

## Layout

- `src/core`: the catalog and its built-in copy, fetching and checking the
  catalog and downloads, the install and registry logic, and settings
- `src/state.rs`, `src/theme.rs`, `src/icons.rs`: app state and its flows, the
  palettes and the line icons, free of GPUI
- `src/ui`: the GPUI views (window frame and sidebar, store, detail and
  screenshot viewer, library, about) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
