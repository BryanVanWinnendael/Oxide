# Oxide Post

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Post icon"></p>

A local-first HTTP workspace. Send requests, keep them in collections, and move
between environments without leaving the desk. No account needed; connect GitHub
if you want your workspaces saved in a private repository of your own.

Oxide Post is built with Rust and [GPUI](https://www.gpui.rs). It was ported from
the earlier Go version, Go Post, and reads its data unchanged.

## Features

- GET, POST, PUT, PATCH, DELETE and other HTTP methods
- Collections and folders for requests, with bearer/basic authorization
- Environments with variables; secret values are masked on screen
- Headers (with suggestions), query params, body types (JSON, text, XML) and per-request auth
- Client-certificate support and request history
- Import from Postman, Yaak, Insomnia, Hoppscotch, cURL or an Oxide Post backup; export a backup or a Postman collection
- Optional GitHub sync: workspaces saved to your own private repository, and shared between your devices, without tokens or passwords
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

The installer is built from `installer\oxide-post.nsi` by the release workflow in
`.github/workflows/release.yml`; see the repository's `RELEASING.md`.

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

## GitHub sync

Open Settings > GitHub, sign in or paste a token, then pick one of your
repositories, private or public, or create a new private one. A public
repository asks for confirmation first, because anyone could read your
workspaces. The token is a classic one with the `repo` scope, or a fine-grained
one with read and write access to the contents of the repository.

- Workspaces (collections, requests, environments) and custom themes are kept in
  `oxidepost.json`, in the backup format. Each save is a commit.
- Oxide Board can use the same repository and the same token: each app only touches
  its own file.
- These never leave the device: bearer tokens and passwords, variables marked as
  secret, and the values of headers, parameters and variables whose name looks
  like a secret (`Authorization`, `Cookie`, `X-Api-Key`, `access_token`, ...).
  They are blank on GitHub and on a new device, and an update from GitHub does
  not touch the ones you have. References such as `{{token}}` are kept.
- History, responses, client certificates, open tabs, the active environment and
  the settings of the device stay local too.
- URLs, bodies, descriptions and other values are saved as written. Put a secret
  that belongs in one of those in a secret variable.
- Changes are sent a few seconds after you stop editing, and changes from other
  devices are fetched every five minutes. This can be turned off.
- When the workspaces changed both here and on GitHub, nothing is overwritten
  until you choose: keep both, this device's, or GitHub's. Choosing GitHub's
  leaves a full copy in `oxidepost.before-sync.json` in the data folder.
- The connection is kept in `github.json` in the data folder. The sign-in in it is
  encrypted with Windows DPAPI for your user and is never part of a backup.

Signing in through the browser needs a GitHub OAuth app with "Enable Device
Flow" on; its client ID (public, not a secret) is `CLIENT_ID` in
`src/core/github.rs`. While that is empty, only the token field is offered. Debug
builds read `OXIDE_POST_GITHUB_CLIENT_ID`, and `OXIDE_POST_GITHUB_API` to use a
stand-in server.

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
- `src/core/github.rs`, `src/core/sync.rs`, `src/connection.rs`: the GitHub requests, the sync rules and when a sync runs
- `src/state.rs`, `src/editor.rs`, `src/theme.rs`: app state, the theme editor's draft and the palettes, free of GPUI
- `src/ui`: the GPUI views (main window, settings, theme editor) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
