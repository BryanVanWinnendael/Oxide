# Oxide Board

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Board icon"></p>

A local-first kanban board. Plan work in lanes of cards, and keep a separate set
of boards for every workspace. No account, no cloud.

Oxide Board is built with Rust and [GPUI](https://www.gpui.rs). It was ported from
the earlier Go version (Go Board) and reads its data file unchanged.

## Features

- Boards with lanes and cards; drag cards between lanes and drag lanes to reorder them
- Workspaces, each with its own boards and its own look
- Labels, due dates (overdue ones turn red), descriptions and checklists on cards
- Card limits per lane: the count turns amber at the limit and red past it
- Filter the board by text or by label
- Command palette for jumping to any board, workspace or action
- Backup and restore of everything as one JSON file
- Customise the theme and look: Dark, Light, System and extra palettes, or your own themes with tinted window chrome, a workspace colour and a gradient background; window material is per workspace

## Screenshots

| Screen | Night | Day |
|---|---|---|
| Board | <img src="resources/preview1.png" width="380" alt="Board, dark"> | <img src="resources/preview-light1.png" width="380" alt="Board, light"> |
| Card details | <img src="resources/preview2.png" width="380" alt="Card details, dark"> | <img src="resources/preview-light2.png" width="380" alt="Card details, light"> |
| Another workspace | <img src="resources/preview3.png" width="380" alt="Studio workspace, dark"> | <img src="resources/preview-light3.png" width="380" alt="Studio workspace, light"> |

## Build and run

From this folder, with stable Rust on Windows:

```powershell
cargo run --release
```

`cargo test` runs the tests of the state and theme logic.

To build the installer into `build\windows-amd64`, with
[NSIS](https://nsis.sourceforge.io) installed (or the copy `mygo` downloads):

```powershell
.\installer\build-installer.ps1
```

## Where data lives

Oxide Board keeps its workspaces and boards in `%APPDATA%\Oxide Board\oxideboard.json`,
and where its windows were in `window-state.json` beside it. The app rewrites
the data file when you make a change; deleting it starts you with the built-in
sample boards. Set `OXIDE_BOARD_DATA_DIR` to use another folder.

On first launch, if `%APPDATA%\Oxide Board` does not exist yet but the folder of
the old name, `%APPDATA%\Go Board`, does, its contents are copied over (the old
folder is left untouched).

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+Space` | Command palette |
| `Ctrl+N` | New card in the first lane |
| `Ctrl+B` | New board |
| `Ctrl+Shift+N` | New workspace |
| `Ctrl+F` | Filter cards |
| `Ctrl+1` / `Ctrl+2` | Board / Workspaces |
| `Ctrl+S` | Show or hide the sidebar |
| `Ctrl+T` or `Ctrl+,` | Settings |
| `Esc` | Close the card or lane composer |

## Layout

- `src/core`: the data model, move helpers and the JSON store
- `src/state.rs`, `src/editor.rs`, `src/theme.rs`: app state, the theme editor's draft and the palettes, free of GPUI
- `src/ui`: the GPUI views (main window, settings, theme editor) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
