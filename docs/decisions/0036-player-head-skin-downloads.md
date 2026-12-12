# 0036: Player-head skins are downloaded only when the user turns it on, only from Mojang's hosts, by the app

- **Status:** Accepted (M16 task 4)
- **Date:** 2026-12-04

## Context

A player head shows a skin that isn't in the save or the jar: the save holds a profile (a
name, a UUID and usually a base64 `textures` property naming a URL on
`textures.minecraft.net`). Custom heads carry only that property. Showing the real skin
needs the network, which Aktis has never used, and a save file decides which URLs it names.
Looking up a name or UUID also tells Mojang which players are in the save.

## Decision

1. **Off by default, one switch:** Home › Minecraft › Skins › Download, saved app-wide.
   Without it, Aktis never opens a connection; `aktis render` never downloads.
2. **The app downloads, libraries don't:** `aktis-assets` only decodes profiles and holds a
   `Skins` set; `aktis-render` only reads it. The network code (`ureq` with rustls, no
   OpenSSL) lives in `aktis-app`, in the load's Assets stage.
3. **Fixed hosts:** skins only from `textures.minecraft.net/texture/<letters and digits>`;
   lookups only from `sessionserver.mojang.com` (by UUID) and `api.mojang.com` (by a valid
   player name). Responses are size-limited and must decode as a skin.
4. **Cache by texture hash, keep forever:** `<OS cache folder>/Aktis/skins/<hash>.png`.
   The hash names the picture, so a cached file never goes stale. Cached skins are used with
   the switch off, so a world downloaded once renders the same offline.
5. **Fallback:** without a skin a head shows the game's default skin for its UUID.

## Consequences

- Renders with the switch on may differ from renders before it, and from machines without
  the cache; copying the cache folder carries skins along.
- New dependencies `ureq`, `rustls`, `ring` and `webpki-roots` (bundled root certificates)
  in the app, and `base64` in `aktis-assets`.
- Lookups aren't cached between loads; Mojang rate-limits them.

## Alternatives considered

- **Always download:** surprising network use and a privacy leak for a render tool.
- **Users pick skin files by hand:** planned for players (M17), but impractical for worlds
  full of custom heads.
- **Download in `aktis-render` or `aktis-assets`:** library crates would gain network
  access and a TLS stack every engine test pulls in.
