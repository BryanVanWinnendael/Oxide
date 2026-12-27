# Oxide Board

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Board icon"></p>

A local-first kanban board. Plan work in lanes of cards, and keep a separate set
of boards for every workspace. No account needed; connect GitHub if you want
your boards saved in a private repository of your own.

Oxide Board is built with Rust and [GPUI](https://www.gpui.rs). It was ported from
the earlier Go version (Go Board) and reads its data file unchanged.

## Features

- Boards with lanes and cards; drag cards between lanes and drag lanes to reorder them
- Workspaces, each with its own boards and its own look; switch with the dots at the bottom of the sidebar
- Labels in a built-in color or any color you pick, tags, due dates (overdue ones turn red), descriptions and checklists on cards
- Relations between the cards of a board: blocked by, blocks, relates to, duplicates and duplicated by. A card shows "Blocked" until the cards it waits for reach the last lane
- Card limits per lane: the count turns amber at the limit and red past it
- Card rules per lane: new cards in the lane start with a label, tags, a due date a number of days ahead, and a checklist
- Filter the board by text, by `#tag` or by label
- Command palette for jumping to any board, workspace or action
- Backup and restore of everything as one JSON file
- Optional GitHub sync: boards and workspaces saved to your own private repository, and shared between your devices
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

The installer is built from `installer\oxide-board.nsi` by the release workflow in
`.github/workflows/release.yml`; see the repository's `RELEASING.md`.

## Where data lives

Oxide Board keeps its workspaces and boards in `%APPDATA%\Oxide Board\oxideboard.json`,
and where its windows were in `window-state.json` beside it. The app rewrites
the data file when you make a change; deleting it starts you with the built-in
sample boards. Set `OXIDE_BOARD_DATA_DIR` to use another folder.

On first launch, if `%APPDATA%\Oxide Board` does not exist yet but the folder of
the old name, `%APPDATA%\Go Board`, does, its contents are copied over (the old
folder is left untouched).

## GitHub sync

Open Settings > GitHub and choose "Sign in with GitHub". Enter the code Oxide
Board shows on GitHub's page, then pick one of your repositories, private or
public, or create a new private one. A public repository asks for confirmation
first, because anyone could read your boards. A pasted token works too: a
classic one with the `repo` scope, or a fine-grained one with read and write
access to the contents of the repository.

- Workspaces, boards and custom themes are kept in `oxideboard.json`, in the
  backup format. Each save is a commit. Which board is open, the accent and
  other device settings stay local.
- Oxide Post can use the same repository and the same token: each app only touches
  its own file.
- Changes are sent a few seconds after you stop editing, and changes from other
  devices are fetched every five minutes. This can be turned off.
- When the boards changed both here and on GitHub, nothing is overwritten until
  you choose: keep both, this device's, or GitHub's. Choosing GitHub's leaves a
  copy in `oxideboard.before-sync.json` in the data folder.
- The connection is kept in `github.json` in the data folder. The sign-in in it is
  encrypted with Windows DPAPI for your user and is never part of a backup.

Signing in needs a GitHub OAuth app with "Enable Device Flow" on; its client ID
(public, not a secret) is `CLIENT_ID` in `src/core/github.rs`. While that is
empty, only the token field is offered. Debug builds read
`OXIDE_BOARD_GITHUB_CLIENT_ID`, and `OXIDE_BOARD_GITHUB_API` to use a stand-in
server.

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+Space` | Command palette |
| `Ctrl+N` | New card in the first lane |
| `Ctrl+B` | New board |
| `Ctrl+Shift+N` | New workspace |
| `Ctrl+F` | Filter cards |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous workspace |
| `Alt+1` to `Alt+9` | Open that workspace, in the order of the dots |
| `Ctrl+1` / `Ctrl+2` | Board / Workspaces |
| `Ctrl+S` | Show or hide the sidebar |
| `Ctrl+T` or `Ctrl+,` | Settings |
| `Esc` | Close the card or lane composer |

## Layout

- `src/core`: the data model, move helpers and the JSON store
- `src/core/github.rs`, `src/core/sync.rs`, `src/connection.rs`: the GitHub requests, the sync rules and when a sync runs
- `src/state.rs`, `src/editor.rs`, `src/theme.rs`: app state, the theme editor's draft and the palettes, free of GPUI
- `src/ui`: the GPUI views (main window, settings, theme editor) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
