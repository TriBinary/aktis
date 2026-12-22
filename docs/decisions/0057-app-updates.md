# 0057: The app updates itself from a signed manifest, from GitHub or any mirror

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Users install Aktis from a `.dmg` (macOS) or an installer or `.zip` (Windows) and have had to
watch GitHub for new releases. The maintainer asked for automatic updates from GitHub now,
and from mirrors on other nodes later. A mirror is a server we don't control, and a mirror
that is broken or hostile must not be able to install other code, or older code, on a
user's machine. ADR 0036 sets the privacy rule: Aktis doesn't open network connections the
user didn't ask for. Packages are not code-signed yet (ADR 0021), so the operating system
can't vouch for a downloaded update either.

## Decision

1. **Trust a signature, not the server.** Each release carries `aktis-update.json`: the
   version, the notes and, per package kind, the file name, size and SHA-256. The release
   workflow signs it with **minisign** (Ed25519). The secret key is the repository secret
   `UPDATE_SIGNING_KEY`, and the public keys are compiled into `aktis-update::keys`, so a
   key can be rotated over one release. The app checks the signature, refuses a version
   that isn't newer than its own, and checks every download's size and hash.
2. **Sources are a list.** The `github:TriBinary/aktis` source reads Releases ("latest" for
   Stable, the API's list for Beta). A mirror is an `https://` base URL with a fixed layout:
   `<base>/<channel>/aktis-update.json[.minisig]` and `<base>/v<version>/<file>`. The
   sources are tried in order. A package may come from a different source than the
   manifest. `AKTIS_UPDATE_SOURCES` replaces the list for testing. Adding mirrors means
   changing `DEFAULT_SOURCES`, or later a signed mirror list.
3. **Channels:** Stable (releases) and Beta (pre-releases too). The default is the running
   version's channel; Edit › Updates › Beta versions changes it.
4. **Ask once, then at most once a day.** The first start of a release build asks "Check for
   updates?" and saves the answer. Edit › Updates has Check Now, Check automatically and
   Beta versions. `aktis render` never checks.
5. **Download in the background, install on quit.** The package goes to the OS cache folder
   (`Aktis/updates`). It is applied when the app quits; "Restart to update" quits and starts
   the app again.
   - **Windows installer:** run `setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
     /CLOSEAPPLICATIONS [/RELAUNCH=1]`. The fixed `AppId` upgrades in place, and
     `aktis.iss` starts the app when it sees `/RELAUNCH=1`.
   - **macOS `.app` and portable Windows folder:** the package is unpacked to
     `.aktis-update/` beside the install (`hdiutil` + `ditto` for the `.dmg`, the `zip`
     crate for the `.zip`). Then the **new** binary runs with `--finish-update <pid>
     <staged> <target> [--relaunch]`. It waits for the old process to end, moves the old
     install aside, moves (or copies) the new one in, and puts the old one back if that
     fails. The next start removes the folder and reports a failure.
   - If that folder can't be written, or the install is something else (a development
     build, Linux), the app only shows the new version and opens the download or the
     release page.
6. **Only release builds install.** The release workflow builds with `AKTIS_RELEASE=1`.
   Other builds are `Install::Manual`, and they don't check at all unless
   `AKTIS_UPDATE_SOURCES` is set.
7. **A crate of its own, `aktis-update`,** used only by `aktis-app`. It holds the network,
   signature, download and swap code, with no UI and no settings. The app holds the
   settings, the worker thread and the UI.

## Consequences

- An attacker needs the signing key. TLS, GitHub and mirrors only carry signed bytes.
  Losing the key means shipping a new key in a release that users install by hand, so keep
  the key offline apart from the secret.
- Releases without the secret still publish, but with no manifest: installed apps simply
  aren't offered them. The publish job fails if the secret is there but `keys.rs` has no
  public key.
- Until the maintainer creates the key pair and fills in `keys.rs`, `public_keys()` is
  empty and no build checks.
- New dependencies: `minisign-verify` (MIT, no dependencies), `semver`, and `ring` (already
  in the tree through rustls) for SHA-256. `zip`, `sysinfo` and `ureq` are reused.
- Full packages only (about 60 MB each, mostly OIDN); no delta updates.
- When code signing arrives (M23 tasks 2–3), the swapped `.app` and the installer are
  signed like any download. The update path doesn't change.
- A Restart whose quit is cancelled (unsaved changes) still relaunches at the next quit.

## Alternatives considered

- **Trusting HTTPS and GitHub alone:** this can't be extended to mirrors, which are the
  point of the design.
- **Sparkle (macOS) and WinSparkle:** two native frameworks with their own UI and feed
  formats, and Sparkle wants Developer ID signing that we don't have yet.
- **`self_update`, `cargo-dist`'s updater or the Tauri updater:** these tie the update
  to GitHub or to their own packaging, and they don't handle a bundled `.app` with dylibs
  plus our Inno Setup installer.
- **Ed25519 with `ring` and a homemade signature format:** a few lines less, but minisign's
  CLI and file format are standard, auditable, and easy for the maintainer to use by hand.
- **Checking on by default without asking:** this breaks ADR 0036's rule that nothing
  connects unless the user asked.
