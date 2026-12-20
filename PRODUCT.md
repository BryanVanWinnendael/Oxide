# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

People on Windows 10/11 who use or want the Oxide apps. They want one place to discover what the suite contains, install an app, open it, and remove it again without hunting through folders or Settings.

## Product Purpose

Oxide Hub is the desktop home for the Oxide suite. It presents each app with a real preview from the public catalog, downloads the Windows setup you choose, shows whether the app is installed and at which version, launches it, and uninstalls it. Success is one obvious action per state and no ambiguity about what is installed.

## Positioning

One install, an always-current suite: Oxide Hub reads `catalog.json` from the project's latest GitHub release, so new apps and updates appear without installing a new hub. No account or store service is involved; only the setup you choose is downloaded.

## Operating Context

Windows desktop app written in Rust with GPUI and gpui-component, frameless with a custom titlebar. Apps install per user through NSIS into `%LOCALAPPDATA%\Programs`, register under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall`, and expose an `Uninstall.exe`. Oxide Hub sits on the same machine and manages those installs directly.

## Capabilities and Constraints

- Windows only, per-user installs, no elevation.
- The suite's apps include Oxide Post (HTTP workspace), Oxide Mail (IMAP/SMTP mail client) and Oxide Board (kanban boards per workspace).
- The app list, versions, setup URLs and screenshot URLs come from `catalog.json` in the latest GitHub release; see `RELEASING.md`.
- Each app has a name, one-line description, version, preview image and https setup URL.
- Oxide Post, Oxide Mail and Oxide Board include a theme editor: built-in palettes, custom themes with a tinted window chrome, a coloured workspace or stage and a gradient background, plus a window material. Oxide Post and Oxide Board keep the look per workspace; Oxide Mail keeps it per account.
- Store, Library, and About are the only sections.
- Installed state and version are read from the Windows uninstall registry; no background service.
- Install downloads the setup to a local cache, runs it silently (`/S`), then waits for Windows to list the app. Uninstall runs silently too.
- If the catalog cannot be reached, the built-in list stays usable and the hub offers Retry.
- The hub itself is a Rust/GPUI app and ships with its own NSIS Windows installer.

## Brand Commitments

The Oxide family look: Nocturne dark palette (`#0a0b0f` ground, `#15161c` panels) with a black-or-white hub accent (white on Nocturne, black on Daylight), Segoe UI, rounded panels, restrained 1px borders, bespoke frameless titlebar. Oxide Hub may borrow the storefront framing people know from Steam and Epic (featured app, preview art, library) but must stay inside the family's visual language.

## Evidence on Hand

- `oxide-post/resources/preview1.png`, `preview2.png`, `preview3.png`: real captures of Oxide Post.
- `oxide-mail/resources/preview1.png`: real capture of Oxide Mail.
- `oxide-board/resources/preview1.png`, `preview2.png`, `preview3.png`: captures of Oxide Board with its built-in sample boards.
- Each app's `resources/icon.png` is its own mark; Oxide Hub keeps only its own icon.
- `catalog.json`: the published catalog schema and the real URLs used by the hub.
- `RELEASING.md`: exact release assets and the publish flow.
- Setup executables and images are attached to the GitHub release, not committed.
- No customers, testimonials, benchmarks, or pricing claims exist; none may be invented.

## Product Principles

1. State first: installed, available, working, or failed is legible before any decoration.
2. One click to install, one click to open, one click to remove; every action names its result.
3. Show the real app: previews are captures of the software, never artist's impressions.
4. Keep discovery honest: the apps in the catalog, described by what they do, with no invented proof.
5. Stay inside the suite's visual language so Oxide Hub feels shipped by the same hand.

## Accessibility & Inclusion

Keyboard reachable controls with visible focus, text contrast that holds in both palettes, and status conveyed by words as well as colour.
