# Assets (`aktis-assets`)

## Purpose

Provide every block's geometry and textures (including PBR maps) from the user's Minecraft
installation and resource packs.

## Status

**In progress.** Implemented: install discovery (`install` module), `ResourceLocation`
(parsing, asset paths) and `AssetStack` (reading files from the client jar and resource packs,
top of stack first) and blockstate parsing/model selection (`BlockStateDef`). Everything from
block models on is `Planned`.

## Design

| Piece | Status | Notes |
|---|---|---|
| Minecraft install discovery | Working | See "Install discovery" below. |
| Client jar reader | Working | Read straight from the jar zip; never extracted. |
| Resource pack reader | Working | Zip or folder; `pack.mcmeta` description is read (format checks `Planned`). |
| Asset stack lookup | Working | Top of stack wins, like the in-game pack screen. See "Asset stack" below. |
| Blockstates | Working | See "Blockstates" below. |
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

### Asset stack

`AssetStack::push(AssetSource)` opens a source and puts it on top; the client jar goes in
first, then packs from lowest to highest priority.

| Method | Does |
|---|---|
| `read(path)` | Bytes from the highest source that has `path`, else `FileNotFound` |
| `read_asset(loc, kind, ext)` | `read` of `assets/<ns>/<kind>/<path>.<ext>`, else `NotFound(loc)` |
| `contains(path)` | Whether any source has `path` |
| `list(prefix)` | All files under a folder, merged over sources, sorted, deduplicated |
| `namespaces()` | Namespaces under `assets/` |
| `pack_meta(source)` | Description from a pack's `pack.mcmeta` (text components flattened) |

- **Paths** are zip-style: relative, `/`-separated. Empty, absolute, `\`, `.` and `..` paths
  are rejected (`InvalidPath`), so a folder pack can't be escaped. Folder sources join path
  components one by one, which keeps Windows working.
- **Zips** (jar or pack) have their entry names indexed when opened, so `contains`/`list`
  don't touch the file. Decompressing takes a per-zip `Mutex`; the stack is `Send + Sync`.
- **Folders** are checked on disk at lookup time (no index), so edits to an unpacked pack show
  up on the next read.
- A missing or invalid `pack.mcmeta` is logged, not an error. A file that isn't a valid zip
  is an error (`Zip`).

### Blockstates

`BlockStateDef::load(stack, block)` reads `assets/<ns>/blockstates/<block>.json`;
`def.models(props, pos)` returns the `ModelRef`s to draw (model, `x`/`y` rotation, `uvlock`,
`weight`).

| Form | Selection |
|---|---|
| `variants` | Keys are property subsets (`facing=north,half=top`; `""` and legacy `normal` match all). The **first matching key in file order** wins; no match → no models. |
| `multipart` | Every case whose `when` holds adds one model. Conditions: `{"prop": "a\|b", …}` (all must hold), `{"OR": […]}`, `{"AND": […]}`, `"!a\|b"` negation. Bool/number values are compared as text. A missing property matches no value. |

- **Weighted lists** pick one model with `position_seed(pos)` (splitmix64 over the packed
  coordinates; multipart mixes in the case index). It is deterministic across runs and
  platforms but **does not reproduce the game's pick** for a position: we don't port vanilla
  code (CLAUDE.md rule 5).
- `is_position_dependent()` is false when every list has one model, so callers can cache
  results per block state.
- **Validation:** rotations must be 0/90/180/270, weights ≥ 1, lists non-empty, and exactly
  one of `variants`/`multipart` present; otherwise `InvalidAsset`. Malformed JSON is `Json`.
- Survey of the 26.3 jar (1 288 files): 1 184 `variants`, 104 `multipart`, 38 with weighted
  lists; only `x`, `y`, `uvlock`, `weight` occur, and conditions use `OR`/`AND`/`a|b` (no `!`).

## Open questions

- Which Minecraft versions to support first? **Decided for M1:** 26.3 only; older versions
  later.
- Other launchers (MultiMC forks with portable layouts, CurseForge, Modrinth App)? Currently
  only reachable via `scan_dir` if they use one of the two layouts above.
- `scan_dir` on a single Prism instance assumes the default `InstanceDir` (data folder =
  grandparent of the instance) to find the client jar.
- Weighted variants (grass, stone, sand…) pick different models than in-game at the same
  position. Is matching the game worth deriving its position hash? (Default: no; revisit if
  side-by-side comparisons matter.)
- Per-zip lock serialises parallel reads from one jar. Fine for M1; if loading becomes
  lock-bound, give each worker its own `ZipArchive` handle. (Default: revisit when Task 5/7
  profiling shows it.)
- Should `pack_format` / `supported_formats` be checked against the game version? (Default:
  warn only, `Planned`.)
- How to load modded assets (Fabric/Forge mod jars as extra sources)?
