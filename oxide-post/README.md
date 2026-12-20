# Oxide Post

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Post icon"></p>

A local-first HTTP workspace. Send requests, keep them in collections, and move
between environments without leaving the desk. No account, no cloud.

Oxide Post is built with Rust and [GPUI](https://www.gpui.rs). It was ported from
the earlier Go version, Go Post, and reads its data unchanged.

## Features

- GET, POST, PUT, PATCH, DELETE and other HTTP methods
- Collections and folders for requests, with bearer/basic authorization
- Environments with variables; secret values are masked on screen
- Headers (with suggestions), query params, body types (JSON, text, XML) and per-request auth
- Client-certificate support and request history
- Import from Postman, Yaak, Insomnia, Hoppscotch, cURL or an Oxide Post backup; export a backup or a Postman collection
- Command palette for jumping to any page or action
- Customise the theme and look: Dark, Light, System and extra palettes, or your own themes with tinted window chrome, a workspace colour and a gradient background; window material is per workspace

## Screenshots

| Screen | Night | Day |
|---|---|---|
| Request and response | <img src="resources/preview1.png" width="380" alt="Request workspace, dark"> | <img src="resources/preview-light1.png" width="380" alt="Request workspace, light"> |
| Environment manager | <img src="resources/preview2.png" width="380" alt="Environments, dark"> | <img src="resources/preview-light2.png" width="380" alt="Environments, light"> |
| Command palette | <img src="resources/preview3.png" width="380" alt="Command palette, dark"> | <img src="resources/preview-light3.png" width="380" alt="Command palette, light"> |

## Build and run

From this folder, with stable Rust on Windows:

```powershell
cargo run --release
```

`cargo test` runs the tests of the model, store, HTTP, import/export, query,
auth, certificate and theme logic.

To build the installer into `build\windows-amd64`, with
[NSIS](https://nsis.sourceforge.io) installed (or the copy `mygo` downloads):

```powershell
.\installer\build-installer.ps1
```

## Where data lives

Oxide Post keeps its workspaces in `%APPDATA%\Oxide Post\oxidepost.json`, with client
certificates in the `certificates\` folder beside it and where its windows were
in `window-state.json`. Certificate passwords go to the Windows Credential
Manager. The app rewrites the data file when you make a change; deleting it
starts you with the built-in starter kit. Set `OXIDE_POST_DATA_DIR` to use another
folder.

On first start, if `%APPDATA%\Oxide Post` does not exist yet but the legacy
`%APPDATA%\Go Post` folder does, its contents are copied over (`gopost.json`
becomes `oxidepost.json`). The old folder is left untouched. Certificate
passwords saved by Go Post are still read from the Credential Manager.

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+Space` | Command palette |
| `Ctrl+Enter` | Send the active request |
| `Ctrl+N` | New request |
| `Ctrl+Shift+N` | New workspace |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Request / Collections / Environments |
| `Ctrl+4` / `Ctrl+5` / `Ctrl+6` | Certificates / History / Workspaces |
| `Ctrl+S` | Show or hide the sidebar |
| `Ctrl+T` or `Ctrl+,` | Settings |
| `Esc` | Close the open menu, popover or dialog |

## Layout

- `src/core`: the data model, JSON store, HTTP client, auth, certificates, query and import/export helpers
- `src/state.rs`, `src/editor.rs`, `src/theme.rs`: app state, the theme editor's draft and the palettes, free of GPUI
- `src/ui`: the GPUI views (main window, settings, theme editor) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
