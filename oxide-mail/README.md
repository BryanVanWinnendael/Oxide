# Oxide Mail

<p align="left"><img src="resources/icon.png" width="88" alt="Oxide Mail icon"></p>

A focused IMAP and SMTP client for Windows. Bring several accounts, let the
provider presets fill in the server details, and read mail in a clean split-pane
window. Everything stays on your machine.

Oxide Mail is built with Rust and [GPUI](https://www.gpui.rs). It was ported
from the Go version (Go Mail) and reads the same config and cache files; on
first start it copies an existing `%APPDATA%\Go Mail` folder to
`%APPDATA%\Oxide Mail`, leaving the old folder untouched.

## Features

- IMAP reading and SMTP sending, with app-password guidance for big providers
- Presets for Gmail, Outlook, iCloud, Yahoo and Fastmail
- Several accounts in one window, with a switcher in the sidebar
- Mailboxes with unread counts, drag-to-reorder, plus Flagged and Shared views
- Search, filters, attachments, and a background message cache
- Compose with a rich-text toolbar, signatures and signature images
- Customise the theme and look: Dark, Light, System and extra palettes, or your own themes with tinted window chrome, a stage colour and a gradient background; window material is per account
- Command palette for composing, settings, accounts and themes

## Screenshots

| Screen | Night | Day |
|---|---|---|
| Inbox and reading pane | <img src="resources/preview1.png" width="380" alt="Mailbox, dark"> | <img src="resources/preview-light1.png" width="380" alt="Mailbox, light"> |
| Command palette | <img src="resources/preview2.png" width="380" alt="Command palette, dark"> | <img src="resources/preview-light2.png" width="380" alt="Command palette, light"> |
| Compose | <img src="resources/preview3.png" width="380" alt="Compose, dark"> | <img src="resources/preview-light3.png" width="380" alt="Compose, light"> |

## Build and run

From this folder, with stable Rust on Windows:

```powershell
cargo run --release
```

`cargo test` runs the tests of the store, cache, MIME parsing and building,
IMAP, SMTP, signature, state and theme logic.

To build the installer into `build\windows-amd64`, with
[NSIS](https://nsis.sourceforge.io) installed (or the copy `mygo` downloads):

```powershell
.\installer\build-installer.ps1
```

## Where data lives

Accounts and settings are in `%APPDATA%\Oxide Mail\config.json` (passwords are
encrypted there with Windows DPAPI, never stored in plain text). Fetched
messages are cached in `cache.json` beside it, sender logos in `logos\`, and
where the windows were in `window-state.json`. For tests or a separate
identity, point the app elsewhere:

```powershell
$env:OXIDE_MAIL_CONFIG = "C:\temp\mail\config.json"
$env:OXIDE_MAIL_CACHE  = "C:\temp\mail\cache.json"
$env:OXIDE_MAIL_LOGOS  = "C:\temp\mail\logos"
```

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+Space` | Command palette |
| `Ctrl+T` or `Ctrl+,` | Settings |
| `Ctrl+S` | Show or hide the sidebar |
| `Esc` | Close the open menu, popover or dialog |

## Layout

- `src/core`: the data model, the config store and the message cache
- `src/mail`: the IMAP and SMTP engine, MIME parsing and building, signatures and password protection
- `src/state.rs`, `src/editor.rs`, `src/theme.rs`: app state, the theme editor's draft and the palettes, free of GPUI
- `src/ui`: the GPUI views (main window, settings, theme editor) and their parts
- `assets`: the icon and Windows resources; `installer`: the NSIS setup
