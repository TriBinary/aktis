# Assets (`aktis-assets`)

## Purpose

Provide every block's geometry and textures (including PBR maps) from the user's Minecraft
installation and resource packs.

## Status

**In progress.** Implemented: install discovery (`install` module), `ResourceLocation`
(parsing, asset paths) and `AssetStack` (priority ordering). Everything else is `Planned`.

## Design

| Piece | Status | Notes |
|---|---|---|
| Minecraft install discovery | Working | See "Install discovery" below. |
| Client jar reader | Planned | Read `assets/**` from the jar zip; never extract it into the repo. |
| Resource pack reader | Planned | Zip or folder; read `pack.mcmeta` for format/description. |
| Asset stack lookup | Working (ordering only) | Top of stack wins, like the in-game pack screen. |
| Blockstates | Planned | `variants` and `multipart`; weighted random variants (seeded by position). |
| Block models | Planned | Parent inheritance, texture variables (`#side`), elements, rotations, `uvlock`, tint indices. |
| Texture atlas | Planned | Pack textures into GPU arrays; handle `.mcmeta` animations (first frame for stills). |
| LabPBR | Planned | `_n` (normal, AO, height) and `_s` (smoothness, F0/metal, porosity/SSS, emission). |
| Biome tints | Planned | Grass/foliage/water colormaps. |
| Special-case blocks | Planned | Water/lava, chests, signs, banners, beds etc., which have no plain JSON model. |

**Legal:** assets are read at runtime only. See ADR 0002.

### Install discovery

`install::discover()` scans the default launcher folders that exist; `install::scan_dir(path)`
scans a folder the user picked (vanilla root, Prism data folder, or one Prism instance folder).
Each result is a `GameInstance { name, launcher, version, game_dir, client_jar }`, with
`saves()` (sub-folders of `saves/` holding `level.dat`) and `resource_packs()` (`.zip` files
and folders with `pack.mcmeta`).

| Launcher | Default folder (macOS · Windows · Linux) | One instance per… | Game folder | Client jar |
|---|---|---|---|---|
| Vanilla | `~/Library/Application Support/minecraft` · `%APPDATA%\.minecraft` · `~/.minecraft` | version with `versions/<v>/<v>.jar` | the root | `versions/<v>/<v>.jar` |
| Prism Launcher | `~/Library/Application Support/PrismLauncher` · `%APPDATA%\PrismLauncher` · `~/.local/share/PrismLauncher` | `instances/<i>/` with `instance.cfg` | `<i>/.minecraft` or `<i>/minecraft` | `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar` |

Prism details: the instances folder comes from `InstanceDir=` in `prismlauncher.cfg`
(default `instances`); the name from `name=` in `instance.cfg` (fallback: folder name); the
version from the `net.minecraft` component in `mmc-pack.json` (`version`, then
`cachedVersion`). Instances without that component (or with a broken `mmc-pack.json`) are
skipped with a log message. A Prism client jar only exists after the instance was launched
once, so `GameInstance::has_client_jar()` must be checked before loading.

## Open questions

- Which Minecraft versions to support first? **Decided for M1:** 26.3 only; older versions
  later.
- Other launchers (MultiMC forks with portable layouts, CurseForge, Modrinth App)? Currently
  only reachable via `scan_dir` if they use one of the two layouts above.
- `scan_dir` on a single Prism instance assumes the default `InstanceDir` (data folder =
  grandparent of the instance) to find the client jar.
- How to load modded assets (Fabric/Forge mod jars as extra sources)?
