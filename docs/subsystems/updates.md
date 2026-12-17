# Updates (`aktis-update`, `aktis-app`)

## Purpose

Finding a newer Aktis release, downloading it, and installing it in place on macOS and
Windows. Packages come from GitHub Releases now and from mirrors later. Decision:
[ADR 0057](../decisions/0057-app-updates.md).

## Status

**In progress** (M23 task 8). The code is done and unit-tested: signed manifest, sources
and mirror layout, download with hash check, staging, swap, cleanup, settings, UI and the
release workflow step. **Not yet working end to end:** the signing key hasn't been
created, so `keys::PUBLIC_KEYS` is empty and no build checks. No release has carried a
manifest yet, and the swap and the silent installer haven't been run on real installs.

## Design

### Trust

Nothing a server says is trusted until the signature holds:

1. `aktis-update.json` must carry a minisign signature
   (`aktis-update.json.minisig`) from a key in `crates/aktis-update/src/keys.rs`. Both
   pre-hashed (minisign's default) and plain Ed25519 signatures are accepted.
2. Its version must be newer than the running one (semver; a release is newer than its
   own pre-releases). On Stable, a pre-release manifest is refused.
3. File names must be plain (`[A-Za-z0-9._+-]`, not starting with `.`), and hashes must be
   64 hex digits.
4. A download must have exactly the manifest's size and SHA-256 before it is renamed from
   `<file>.part`.

### Manifest

Written by `scripts/update-manifest.sh <version> <notes.md> <release dir> [<page>]` and
signed in `release.yml`:

```json
{
  "schema": 1,
  "version": "0.3.0",
  "date": "2026-12-20",
  "notes": "…the CHANGELOG section…",
  "page": "https://github.com/TriBinary/aktis/releases/tag/v0.3.0",
  "assets": {
    "macos-arm64":          { "file": "aktis-0.3.0-macos-arm64.dmg",       "size": 0, "sha256": "…" },
    "macos-x64":            { "file": "aktis-0.3.0-macos-x64.dmg",         "size": 0, "sha256": "…" },
    "windows-x64-setup":    { "file": "aktis-0.3.0-windows-x64-setup.exe", "size": 0, "sha256": "…" },
    "windows-x64-portable": { "file": "aktis-0.3.0-windows-x64.zip",       "size": 0, "sha256": "…" }
  }
}
```

`schema` changes only when old apps can't read the new format; this build refuses other
values. Unknown fields are ignored, so adding optional ones is safe.

### Sources

| Source | Manifest | Package |
|---|---|---|
| `github:owner/name` (default `github:TriBinary/aktis`) | Stable: `releases/latest/download/aktis-update.json`. Beta: the newest non-draft release with a manifest in `api.github.com/repos/<repo>/releases?per_page=20` | `releases/download/v<version>/<file>` |
| `https://<base>` (a mirror) | `<base>/stable/` or `<base>/beta/` + `aktis-update.json[.minisig]` | `<base>/v<version>/<file>` |

- Sources are tried in order (`DEFAULT_SOURCES`). The first one whose manifest verifies
  answers. A failing or forged one is logged and the next is asked.
- The package is fetched from the answering source first, then from the others.
- `AKTIS_UPDATE_SOURCES` (comma-separated) replaces the list. It also makes a development
  build check, for testing a mirror: for example
  `AKTIS_UPDATE_SOURCES=http://127.0.0.1:8000`. Plain `http://` works only for `localhost`
  and `127.0.0.1`.
- **Running a mirror:** copy each release's files to `<base>/v<version>/`. Put its
  `aktis-update.json` and `.minisig` in `<base>/beta/`, and also in `<base>/stable/`
  when it isn't a pre-release. Nothing is re-signed, so a mirror needs no key.

### Flow (app, `updates.rs`)

| When | What |
|---|---|
| First start of a release build | Home asks "Check for updates?" (Check / Don't check); dismissing it asks again next start |
| Checks on, 24 h since the last check | Background check (thread `updates`) |
| Edit › Updates › Check Now | The same check, and its result ("Up to date", a failure) shows on Home |
| Newer version found | Downloaded to `<OS cache>/Aktis/updates/` (older files there are removed) and unpacked; Home shows "Downloading 0.3.0… 42 %" |
| Ready | Home shows "Aktis 0.3.0" and **Restart to update**; Edit › Updates › Restart to Update |
| App quits | A ready update is applied (and the app restarted after Restart) |
| Can't update itself | Home shows "Aktis 0.3.0 is out" and **Open** (the download, or the release page) |

Automatic checks stay quiet about "up to date" and failures (they are only logged).
Settings are in `app.ron` → `updates` (see app.md → "Saved state").

### Installs (`install.rs`)

| `Install` | Detected by | Package kind | Applied by |
|---|---|---|---|
| `MacApp` | binary at `*.app/Contents/MacOS/aktis` | `macos-arm64` / `macos-x64` | `.dmg` mounted with `hdiutil`, `Aktis.app` copied with `ditto` to `.aktis-update/` beside the bundle, swapped by `--finish-update`, reopened with `open` |
| `WindowsSetup` | `unins000.exe` beside `aktis.exe` | `windows-x64-setup` | the installer, run silently (`/RELAUNCH=1` restarts the app; `scripts/aktis.iss`) |
| `WindowsPortable` | any other release `aktis.exe` | `windows-x64-portable` | `.zip` unpacked to `.aktis-update/` beside the folder, swapped by `--finish-update` |
| `Manual` | development builds (no `AKTIS_RELEASE` at build time), Linux | — | announced only |

`aktis --finish-update <pid> <staged> <target> [--relaunch]` is run by the **new** binary,
without a console window on Windows. It is handled in `main.rs` before argument parsing.

1. Waits (at most 120 s) for `pid` to end, polled with `sysinfo`.
2. Moves `target` to `.aktis-update/previous`, retrying for 10 s on Windows locks.
3. Moves `staged` to `target`, or copies it when a move fails (on Windows, the running
   helper's folder can't be moved). On failure, puts `previous` back.
4. Restarts the app when asked, and removes `previous`.
5. Writes any failure to `.aktis-update/error.txt`. The next start shows it as a note,
   then removes `.aktis-update/`.

### Code

| Module | Does |
|---|---|
| `aktis-update/manifest.rs` | `Manifest`, `Asset`, `Channel`; `Manifest::verified` (signature, then the rules) |
| `aktis-update/keys.rs` | `PUBLIC_KEYS`, `public_keys()`; the tests' throwaway key and signer |
| `aktis-update/source.rs` | `Source` (GitHub, mirror), `DEFAULT_SOURCES`, `SOURCES_ENV`, URLs |
| `aktis-update/check.rs` | `check`: the first verified manifest and whether it is newer |
| `aktis-update/download.rs` | `download`: fallback across sources, streamed SHA-256, `.part` then rename, reuse, cancel |
| `aktis-update/install.rs` | `Install`, `prepare`, `Prepared::launch`, `finish` / `finish_from_args`, `cleanup` |
| `aktis-update/fetch.rs` | `Fetch` (test stand-in) and `Http` (`ureq`, rustls) |
| `aktis-app/updates.rs` | `Updates` (state, worker thread, daily check, apply on exit), `UpdatePrefs` (saved) |
| `aktis-app/app/updates.rs` | The first-start question and the status on Home's banner row |

## Open questions

- Edit › Updates exists only in the workspace's menus on Windows and Linux. Home there has
  no menu, so changing the settings needs an open project. Should Home get a settings
  page?
- The swap and the silent installer haven't been tried on real installs (they need a
  signed release). Add smoke-test rows once the key exists.
- Should Restart refuse while there are unsaved changes, rather than relaunching at a
  later quit when the quit is cancelled?
- Mirror selection is first-that-answers. Should mirrors be ranked by speed, and should a
  signed `mirrors.json` let new mirrors be added without a release?
- Should release notes from the manifest be shown in the app before restarting?
