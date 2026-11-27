# Assets (`aktis-assets`)

## Purpose

Provide every block's geometry and textures (including PBR maps) from the user's Minecraft
installation and resource packs.

## Status

**In progress.** Implemented: install discovery (`install` module), `ResourceLocation`
(parsing, asset paths) and `AssetStack` (reading files from the client jar and resource packs,
top of stack first), blockstate parsing/model selection (`BlockStateDef`) and block model
resolution + baking (`ModelBaker`). Textures, LabPBR, tints and special blocks are `Planned`.

## Design

| Piece | Status | Notes |
|---|---|---|
| Minecraft install discovery | Working | See "Install discovery" below. |
| Client jar reader | Working | Read straight from the jar zip; never extracted. |
| Resource pack reader | Working | Zip or folder; `pack.mcmeta` description is read (format checks `Planned`). |
| Asset stack lookup | Working | Top of stack wins, like the in-game pack screen. See "Asset stack" below. |
| Blockstates | Working | See "Blockstates" below. |
| Block models | Working | See "Block models" below. |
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

### Block models

`ModelBaker::new(&stack)` caches parsed models and baked results for one loading job.
`resolve(loc)` flattens the parent chain; `bake(&ModelRef)` returns an `Arc<BakedModel>`
(quads + `ambient_occlusion`). `bake(name, &ResolvedModel, x, y, uvlock)` is the pure step.

**Resolution:** walk `parent` up to 32 levels (deeper = cycle → `InvalidAsset`); `builtin/*`
ends the chain. Textures merge child-first; `elements` come from the nearest model that has
any (a child's list replaces the parent's); `ambientocclusion` likewise (default true).
`#var` references are followed through the merged map; an unresolved one gives a quad with
`texture: None` and a warning.

**`BakedQuad`:**

| Field | Meaning |
|---|---|
| `positions` | 4 corners in block units (0..1, may exceed for oversized elements), CCW seen from the front |
| `uvs` | 0..1 within the texture |
| `texture`, `force_translucent` | Texture location; 26.x `{"sprite", "force_translucent"}` flag |
| `tint_index` | Tint slot or `None` |
| `cull_face` | After blockstate rotation |
| `normal` | From the final corners |
| `shade` | Direction for directional shading: the face's nearest direction, or `shade_direction_override` (rotated); `None` if `"shade": false` |
| `light_emission` | Element `light_emission` (0–15) |

**Conventions** (x = east, y = up, z = south):

| Step | Rule |
|---|---|
| Missing face `uv` | The element's footprint on that face (e.g. up = `[x1, z1, x2, z2]`, north = `[16−x2, 16−y2, 16−x1, 16−y1]`) |
| Face `rotation` | Turns the texture clockwise in 90° steps |
| Element `rotation` (`axis` + `angle`) | Right-handed about the axis through `origin`, any angle. Checked against wall torches: z −22.5° leans the top to +X. `rescale` stretches the two other axes by 1/cos(angle). |
| Element `rotation` (`x`/`y`/`z`, 26.x) | Applied X, then Y, then Z. **Unverified** (one vanilla model uses it: hanging sign rot 3). |
| Blockstate `x`/`y` | Clockwise looking down the positive axis (`y=90`: north → east; `x=90`: north → down); X first, then Y; about the block centre |
| `uvlock` | UVs are remapped about (8, 8) so the texture keeps the default orientation of the direction the face now points to (world-aligned) |

Ignored keys: `display`, `gui_light`, `groups`, `texture_size`, `name`, `__comment`.
Survey of the 26.3 jar: 10 290 blockstate model refs bake into 106 081 quads; 114 models have no
elements (air, fluids, block entities…).

## Open questions

- Which Minecraft versions to support first? **Decided for M1:** 26.3 only; older versions
  later.
- Other launchers (MultiMC forks with portable layouts, CurseForge, Modrinth App)? Currently
  only reachable via `scan_dir` if they use one of the two layouts above.
- `scan_dir` on a single Prism instance assumes the default `InstanceDir` (data folder =
  grandparent of the instance) to find the client jar.
- Multi-axis element rotation order (X→Y→Z) is a guess; check the hanging sign in the viewport
  (Task 9/10). Same for the overall look of `uvlock` and 22.5° elements.
- Weighted variants (grass, stone, sand…) pick different models than in-game at the same
  position. Is matching the game worth deriving its position hash? (Default: no; revisit if
  side-by-side comparisons matter.)
- Per-zip lock serialises parallel reads from one jar. Fine for M1; if loading becomes
  lock-bound, give each worker its own `ZipArchive` handle. (Default: revisit when Task 5/7
  profiling shows it.)
- Should `pack_format` / `supported_formats` be checked against the game version? (Default:
  warn only, `Planned`.)
- How to load modded assets (Fabric/Forge mod jars as extra sources)?
