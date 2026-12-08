# Assets (`aktis-assets`)

## Purpose

Provide every block's geometry and textures (including PBR maps) from the user's Minecraft
installation and resource packs.

## Status

**Working** (0.1.0). Implemented: install discovery (`install` module), `ResourceLocation`
(parsing, asset paths) and `AssetStack` (reading files from the client jar and resource packs,
top of stack first, `AssetStack::open` for a jar plus packs with pack-format checks),
blockstate parsing/model selection (`BlockStateDef`) and block model resolution + baking
(`ModelBaker`), item definitions and item models (`ItemDefinition`,
`ModelBaker::bake_item`: display transforms, extruded `builtin/generated` sprites), painting
variants (`PaintingVariant`), the block
texture array (`TextureArray`) with LabPBR normal/specular maps aligned to its layers, and
biome colours (`BiomeColors`, M10 task 2), the moon's phase textures (`MoonPhases`, M12 task
10), the cloud map (`CloudMap`, M12 task 8) and block tags (`BlockTags`, M14 task 1, for
material overrides). M16: bitmap fonts (`Font`; M21 task 12: the `unihex` fallback), the 16 dye colours (`DyeColor`), banner
patterns (`banner_pattern_texture`, `compose_banner`; M17: `shield_pattern_texture`, the
same under `textures/entity/shield/`) and generated images packed into the
texture array (`TextureArray::build_with_images`, ADR 0034), player skins (`Skins`,
`decode_textures`, `default_skin`); see "Fonts", "Dyes and banner patterns", "Skins" and
"Textures". M17: equipment assets (`EquipmentAsset`, `armor_asset`), `skin_is_slim` and
`PaintingVariant::from_parts`; see "Equipment" and "Skins". M20 task 2: animated textures (`TextureAnimations`, `tick_at`); see "Animated textures". M17 task 6: `special` item nodes kept as `SpecialModel` with their fields and `base`, node `transformation`s, and `shield_pattern_texture`; see "Item models". M18 task 8: pack overlays; see "Pack formats".

## Design

| Piece | Status | Notes |
|---|---|---|
| Minecraft install discovery | Working | See "Install discovery" below. |
| Client jar reader | Working | Read straight from the jar zip; never extracted. |
| Resource pack reader | Working | Zip or folder; `pack.mcmeta` description and declared formats are read; overlays (`overlays.entries`) apply by the jar's format (M18 task 8). |
| Pack formats | Working | Pack vs. jar format check, warning only. See "Pack formats" below. |
| Asset stack lookup | Working | Top of stack wins, like the in-game pack screen. See "Asset stack" below. |
| Mod jars | Working (M18) | An instance's `mods/*.jar` between the jar and the packs, `assets/` and `data/` both. See "Mod jars" below. |
| Blockstates | Working | See "Blockstates" below. |
| Block models | Working | See "Block models" below. |
| Painting variants | Working | `PaintingVariant::load(stack, id)` reads `data/<ns>/painting_variant/<id>.json` (in the client jar): `width`, `height` (1–16 blocks), `asset_id` → texture `<ns>:painting/<path>`; `back_texture()` = `minecraft:painting/back`. `PaintingVariant::from_parts(asset_id, width, height)` builds one from an inline save compound (M17); `aktis-world` reads the save's datapack variants with an `AssetStack` of its packs. |
| Item models | Working | Definitions, tints, display transforms, extruded sprites, item components (M16), `special` nodes and node `transformation`s (M17). See "Item models" below. The special renderers' geometry is built in `aktis-render` (render-core.md → "Special item renderers"). |
| Texture array | Working | See "Textures" below. Animated textures (M20 task 2): every frame kept, see "Animated textures". |
| LabPBR | Working | `_n` and `_s` maps loaded with the texture array, decoders for their texels. See "LabPBR maps" below. Used by the path tracer from M3 task 6. |
| Biome colours | Working (M10) | Biome files of the jar and datapacks, colormaps, modifiers. See "Biome colours" below. |
| Block tags | Working (M14) | Block tags of the jar and datapacks, for material overrides. See "Block tags" below. |
| Special-case blocks | Planned | Water/lava, chests, signs, banners, beds etc., which have no plain JSON model. |

**Legal:** assets are read at runtime only. See ADR 0002.

### Install discovery

`install::discover()` scans the default launcher folders that exist; `install::scan_dir(path)`
scans a folder the user picked: a launcher's data folder, its instances folder (`instances/`,
`Instances/`, `profiles/`) or one instance.
Each result is a `GameInstance { name, launcher, version, game_dir, client_jar }`, with
`saves()` (sub-folders of `saves/` holding `level.dat`) and `resource_packs()` (`.zip` files
and folders with `pack.mcmeta`).

| Launcher | Default folder (macOS · Windows · Linux) | One instance per… | Game folder | Client jar |
|---|---|---|---|---|
| Vanilla | `~/Library/Application Support/minecraft` · `%APPDATA%\.minecraft` · `~/.minecraft` | version with `versions/<v>/<v>.jar` | the root | `versions/<v>/<v>.jar` |
| Prism Launcher | `<data>/PrismLauncher` | `instances/<i>/` with `instance.cfg` | `<i>/.minecraft` or `<i>/minecraft` | `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar` |
| MultiMC, PolyMC (M18) | `<data>/PolyMC`; MultiMC only by Add folder | as Prism | as Prism | as Prism; old MultiMC `versions/<v>/<v>.jar` |
| CurseForge (M18) | `~/Documents/curseforge/minecraft` · `%USERPROFILE%\curseforge\minecraft` · none | `Instances/<i>/` with `minecraftinstance.json` | `<i>` itself | `Install/versions/<v>/<v>.jar` |
| Modrinth App (M18) | `<data>/com.modrinth.theseus` and `<data>/ModrinthApp` | `profiles/<i>/` whose version is known | `<i>` itself | `meta/versions/<v>/<v>.jar` |

`<data>` is the OS's data folder: `~/Library/Application Support` · `%APPDATA%` ·
`~/.local/share`. Portable Prism and MultiMC folders are added by hand. Modded instances are
listed under their Minecraft version; the UI label names the launcher, e.g.
"My Pack · 1.21.4 (CurseForge)".

Prism details: the instances folder comes from `InstanceDir=` in `prismlauncher.cfg`
(default `instances`); the name from `name=` in `instance.cfg` (fallback: folder name); the
version from the `net.minecraft` component in `mmc-pack.json` (`version`, then
`cachedVersion`). Instances without that component (or with a broken `mmc-pack.json`) are
skipped with a log message. A Prism client jar only exists after the instance was launched
once, so `GameInstance::has_client_jar()` must be checked before loading (the app lists
such instances greyed out, "No client jar").

MultiMC-style data folders are told apart by their config file: `prismlauncher.cfg`
(Prism), `polymc.cfg` or `multimc.cfg` (MultiMC); `InstanceDir=` is read from whichever
exists. A single instance picked with `scan_dir` finds its data folder as the nearest of up
to 4 folders above it whose config's instances folder holds it (canonical paths compared);
failing that, the nearest with `libraries/com/mojang/minecraft`; then its grandparent.

CurseForge details: name and version from `minecraftinstance.json` (`name`, fallback folder
name; `gameVersion`). Instances without a version are skipped, a broken manifest with a log
line. A single instance's root is two levels up.

Modrinth details: newer app versions keep a profile's Minecraft version in their database,
which isn't read. The version comes from, in order: `profile.json` in the profile
(`metadata.game_version` or `game_version`, older versions); the data version in the
profile's `options.txt` (`version:NNNN`) matched to the `world_version` in each downloaded
jar's `version.json`; the only downloaded version. Otherwise the profile is skipped with a
log line. The name is the profile's folder name.

### Mod jars

M18 task 6. `install::mod_jars(game_dir)` lists every `*.jar` directly in `mods/`, sorted by
file name; `*.jar.disabled`, folders and sub-folders are skipped. A vanilla launcher root (a
folder with `versions/`) gives none: its versions don't load mods. Each scanned
`GameInstance` keeps its list in `mods`.

A mod jar is read like a pack without `pack.mcmeta`: it needs none and never gives a
`PackWarning`. Its `assets/` add blockstates, models and textures for the mod's blocks;
blocks a mod draws with its own code (block entity renderers, connected models) still show
as unknown. Its `data/` adds biomes (a mod's file replaces a vanilla one) and block tags
(files add up across the jar and mods, then the save's datapacks). Jars bundled inside a
mod (Fabric `META-INF/jars/`, Forge `META-INF/jarjar/`) are mostly libraries: they aren't
opened, only counted in a log line.

### Asset stack

`AssetStack::push(AssetSource)` opens a source and puts it on top; the client jar goes in
first, then mod jars (`AssetSource::Mod`, M18), then packs from lowest to highest priority.

| Method | Does |
|---|---|
| `read(path)` | Bytes from the highest source that has `path`, else `FileNotFound` |
| `read_asset(loc, kind, ext)` | `read` of `assets/<ns>/<kind>/<path>.<ext>`, else `NotFound(loc)` |
| `contains(path)` | Whether any source has `path` |
| `list(prefix)` | All files under a folder, merged over sources, sorted, deduplicated |
| `namespaces()` | Namespaces under `assets/` |
| `PackMeta::read(path)` | `pack.mcmeta` of one pack without a stack (`Ok(None)` if it has none; error if it can't be opened) |
| `pack_meta(source)` | `PackMeta` of a pack: description (text components flattened) and declared `formats` |
| `game_pack_format()` | The jar's resource-pack format from its `version.json` |
| `AssetStack::open(jar, packs)` | New stack: the jar, then `packs` **lowest priority first** (the last wins); returns `PackWarning`s (see below) |
| `AssetStack::open_with_mods(jar, mods, packs)` | `open` with mod jars between the jar and the packs, lowest first; a mod that can't be opened is left out with a log line |
| `read_each(path)` | Bytes of `path` from every source that has it, lowest first (block tags add up this way) |
| `mods()` | The mod jars in the stack, lowest first |

- **Paths** are zip-style: relative, `/`-separated. Empty, absolute, `\`, `.` and `..` paths
  are rejected (`InvalidPath`), so a folder pack can't be escaped. Folder sources join path
  components one by one, which keeps Windows working.
- **Zips** (jar or pack) have their entry names indexed when opened, so `contains`/`list`
  don't touch the file. Decompressing takes a per-zip `Mutex`; the stack is `Send + Sync`.
- **Folders** are checked on disk at lookup time (no index), so edits to an unpacked pack show
  up on the next read.
- A missing or invalid `pack.mcmeta` is logged, not an error. A file that isn't a valid zip
  is an error (`Zip`).
- `open` fails only if the jar can't be opened. Each pack problem becomes a `PackWarning`
  (logged at `warn`, `Display` gives a sentence for the UI):

  | Kind | When | Pack used? |
  |---|---|---|
  | `Skipped` | The pack can't be opened (missing, not a zip) | No |
  | `NoMeta` | No readable `pack.mcmeta` | Yes |
  | `Incompatible` | Declared formats don't include the jar's | Yes (the game also only warns) |

### Pack formats

`PackFormat { major, minor }` (minor 0 before 1.21.9), `FormatRange { min, max }` and
`Compatibility` (`Compatible`, `TooOld`, `TooNew`, `Unknown`) live in the `pack` module.

| Source | Read from (first that parses) |
|---|---|
| Pack (`pack.mcmeta`) | `pack.min_format` + `max_format` (each `N`, `[N]` or `[N, M]`; a bare `N` as max means any minor) → `supported_formats` (`N`, `[min, max]` or `{min_inclusive, max_inclusive}`, majors) → `pack_format` (`N`) |
| Client jar (`version.json`) | `pack_version.resource_major` + `resource_minor` → `pack_version.resource` → `pack_version` as a number |

The 26.3 jar reports format **97.1**. A missing side gives `Unknown` and no warning.

**Overlays** (M18 task 8): `overlays.entries` in `pack.mcmeta` lists sub-folders of the pack,
each with its own range. `PackMeta::overlays` keeps every usable entry (`Overlay { directory,
formats }`) in listed order.

| Entry | Read as |
|---|---|
| `min_format` + `max_format` (1.21.9+) | As in a pack's `pack` object |
| `formats` (older) | The `supported_formats` syntax |
| no readable range, or `directory` not one part of `[-_a-zA-Z0-9.]` | Skipped, logged |

When a pack is pushed, the overlays whose range includes the format of the client jar already
in the stack apply. With no jar format, none applies. A lookup in the pack tries the
applying overlays, the last listed first, then the pack's own files. Listing merges them
under pack-root paths, and `read_each` takes the pack's winning copy. Overlays only apply to
resource packs, not to mod jars or the jar. The applying overlays are logged at info level;
the app shows nothing.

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
- `select(props)` returns the matching weighted lists (`Selected { models, salt }`) without a
  position, so callers can pre-bake every choice; `Selected::pick(pos)` gives the same model
  as `models()`.
- `is_position_dependent()` is false when every list has one model, so callers can cache
  results per block state.
- **Validation:** rotations must be 0/90/180/270, weights ≥ 1, lists non-empty, and exactly
  one of `variants`/`multipart` present; otherwise `InvalidAsset`. Malformed JSON is `Json`.
- **Default properties:** since 26.x a save stores a block in its default state as a bare
  name (`"minecraft:grass_block"`, no properties). `fill_defaults(block, props)` adds every
  property the file tests that `props` lacks; callers select with the result (the mesher
  does). The game's defaults are in its code, not the assets, so this is a rule of thumb:

  | Order | Rule | Example |
  |---|---|---|
  | 1 | Per-block override | `hopper` facing `down`; `observer` `south`; `end_rod`, `lightning_rod`, amethyst buds/cluster `up`; `pointed_dripstone` vertical_direction `up`; `*_wall` up `true`; redstone torches lit `true`; mushroom blocks all sides `true` |
  | 2 | Numbers → smallest value used | `age=0`, `candles=1`, `segment_amount=1` |
  | 3 | Booleans → `false`, even if the file only tests `true` | fence sides, `snowy` |
  | 4 | First of `none`, `y`, `lower`, `bottom`, `north`, `straight`, `floor`, `single`, `foot`, `left`, `north_south`, `inactive`, `tip` that the file uses | logs `axis=y`, stairs north/bottom/straight |
  | 5 | Otherwise: `none` for multipart (fails every test, e.g. an unconnected wall side), the first value for variants | |

  Present properties are never changed. In the 26.3 test world, 31 of 320 states (grass
  block, logs, deepslate, tall plants, amethyst…) are bare and were invisible before this.
- Survey of the 26.3 jar (1 288 files): 1 184 `variants`, 104 `multipart`, 38 with weighted
  lists; only `x`, `y`, `uvlock`, `weight` occur, and conditions use `OR`/`AND`/`a|b` (no `!`).

### Block models

`ModelBaker::new(&stack)` caches parsed models and baked results for one loading job.
`resolve(loc)` flattens the parent chain; `bake(&ModelRef)` returns an `Arc<BakedModel>`
(quads + `ambient_occlusion`). `bake(name, &ResolvedModel, x, y, uvlock)` is the pure step.

**Resolution:** walk `parent` up to 32 levels (deeper = cycle → `InvalidAsset`); `builtin/*`
ends the chain. Textures merge child-first; `elements` come from the nearest model that has
any (a child's list replaces the parent's); `ambientocclusion` likewise (default true).
A face's `texture` always names a variable; the leading `#` is optional (vanilla `heavy_core`
writes `"all"`). Variable values are `#other` or a texture location. An unresolved reference
gives a quad with `texture: None` and a warning.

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

`display` is read for items (see "Item models"). Ignored keys: `gui_light`, `groups`,
`texture_size`, `name`, `__comment`.
Survey of the 26.3 jar: 10 290 blockstate model refs bake into 106 081 quads; 114 models have no
elements (air, fluids, block entities…).

### Item models

Since 1.21.4 every item has a definition, `assets/<ns>/items/<id>.json`, whose `model` is a
tree of nodes; leaves name ordinary model files (`item/diamond`, or `block/stone` for block
items). `ItemDefinition::load(stack, item)` parses it into `ItemModel`;
`def.select_with(context, &components)` returns an `ItemSelection`: the `ItemModelRef`s
(model + resolved tints + node transform) to draw, the special renderers met (`specials`:
`SpecialRef { special: SpecialModel { kind, fields, base }, transform }`) and the unknown
types met (`unsupported`);
`def.select(context)` is the same for a plain item (`ItemComponents::default()`).
`ModelBaker::bake_item(model)` bakes one model (cached) into a `BakedItemModel` (quads in
block units, unrotated, plus `DisplayTransforms`).

**Components** (`ItemComponents`, `components.rs`, M16 task 8): the parts of an item stack
that change its look, filled by `aktis-world` from a save: `dyed_color`,
`custom_model_data` (`CustomModelData { floats, flags, strings, colors }`), `map_id`,
`map_color`, `item_model`, `potion_color`, `equipment_asset` (`equippable.asset_id`, M17)
and the set of present component names
(`has(name)` takes bare or namespaced names). It is `Eq + Hash` (floats by bits) so callers
can key caches by it. Game state (time, the holder, the weather…) isn't known.

**Branches** (game state takes "neutral" branches, maintainer, 2026-11-28; components since
M16 task 8):

| Node | Picks |
|---|---|
| `model` | That model, with its `tints` |
| `composite` | Every sub-model |
| `condition` on `custom_model_data` | `on_true` if flag `index` (default 0) is set, else `on_false` |
| `condition` on `has_component` | `on_true` if `component` is present, else `on_false` |
| `condition` (any other property) | `on_false` |
| `select` on `display_context` | The case listing the context (`fixed` for item frames, the display mode for item displays), else `fallback` |
| `select` on `custom_model_data` | The case listing string `index`, else `fallback` |
| `select` on anything else | `fallback`; none → nothing |
| `range_dispatch` on `custom_model_data` | Value = float `index` × `scale` (missing: 0); the entry with the highest threshold ≤ the value, else `fallback` |
| `range_dispatch` (any other property) | As above with value 0 |
| `special` | A `SpecialRef`: `model.type` (bare), the other string fields of `model` (`texture`, `color`, `kind`, `pose`…), `base` (whose display transforms it uses) and the transform above it |
| any node with `transformation` | The node, its transform multiplied into everything below it (`ItemModel::Transformed`) |
| `bundle/selected_item`, `empty` | Nothing |
| unknown type | Nothing; listed in `unsupported` |

**Tints** (`TintSource` as parsed, resolved to `ItemTint` per item, by tint index):

| Type | Colour |
|---|---|
| `constant` | Its `value` |
| `dye` | `dyed_color`, else `default` |
| `potion` | `potion_color`, else `default` (potion effects' colours aren't mixed) |
| `map_color` | `map_color`, else `default` |
| `custom_model_data` | Colour `index` of `custom_model_data`, else `default` |
| `firework`, `team` | `default` |
| `grass` | `ItemTint::Grass` (the caller uses its grass colour; no colormaps yet) |
| unknown | `None` (untinted) |

Colours are ARGB integers (alpha ignored) or `[r, g, b]` floats 0–1.

**Display transforms.** A model's `display` maps contexts (`none`, `thirdperson_*`,
`firstperson_*`, `head`, `gui`, `ground`, `fixed`, `on_shelf`) to `rotation` (degrees),
`translation` (1/16 block, clamped ±80) and `scale` (clamped ±4). They merge along the
parent chain per context (a child's entry replaces the parent's whole entry). A missing
context, and `none`, is the identity. `ItemTransform::matrix()` maps block units to
coordinates centred on the origin: `T(translation/16) · Rx · Ry · Rz · S(scale) · T(−½)`;
the caller places the origin (e.g. a frame's centre).

**`builtin/generated`** (parent chain ending in it, no elements anywhere in the chain): the
`layer0`, `layer1`… sprites (first animation frame) are extruded:

| Part | Rule |
|---|---|
| Front/back | Per layer, one south and one north face over the whole 16×16 square, z 7.5–8.5 (1/16 thick, centred); layer N pushed out by N × 0.01 units so overlays don't share a plane. Transparent texels are cut out by the renderer. The back is mirrored, as seen through the sprite. |
| Sides | Along the outline of the union of all layers' pixels with alpha > 0, on a grid of the largest layer's resolution (smaller layers sampled nearest). Each side texel takes the topmost opaque layer; runs of the same layer merge along rows (up/down) and columns (west/east). The UV spans the middle half of the edge texel across the thickness. |
| Tint, shading | Tint index N for layer N; shaded by direction; no cullfaces. |
| Unreadable layer | Treated as fully opaque (a square with 4 sides), the missing texture is kept (logged). |

**Transformations** (M17 task 6): any node may carry `transformation`, as 16 numbers (a
row-major matrix) or `{translation, left_rotation, scale, right_rotation}` (`T · L · S · R`,
rotations as `[x, y, z, w]` quaternions or `{axis, angle}` in radians). It moves the
node's geometry in block units, after the display transform's centring. In the 26.3 jar the
bed foot (one block south of the head) and the special renderers use it.

26.3 jar, every item in an item frame (`fixed`): 1 658 definitions, 1 613 models (761
generated), 37 212 quads (largest: cobweb, 204), baked in 33 ms; 63 definitions reach a
`special` node: shulker boxes, banners, chests, copper golem statues, heads, shield,
trident (hands only), conduit, decorated pot (before M17 task 6, 62 of them drew nothing). Survey of node types: 1 510 plain `model` roots; `select` on
`trim_material`, `display_context`, `block_state`, `local_time`…; `condition` on
`bundle/has_selected_item`, `using_item`…; tints dye 98, constant 11, grass 6, potion 4,
firework 1.

### Biome colours (`biome.rs`, M10 task 2)

`BiomeColors::load(&stack, &BiomeColors::datapacks(save))` reads every
`data/<ns>/worldgen/biome/<path>.json` of the client jar (id `<ns>:<path>`, nested paths
kept, tags skipped), then the save's datapacks (`<save>/datapacks/*`, zips and folders,
sorted by name, later ones win), and the stack's colormaps. `tints(name)` gives a biome's
`BiomeTints` (grass, foliage, dry foliage, water, modifier, temperature, downfall,
precipitation); unknown biomes read as plains (`BiomeInfo::PLAINS`).

| Field (`effects`) | Use |
|---|---|
| `grass_color`, `foliage_color`, `dry_foliage_color` | Fixed colour; else the colormap |
| `water_color` | Water tint (default `#3F76E4`) |
| `grass_color_modifier` | `dark_forest`: `((c & 0xFEFEFE) + 0x28340A) >> 1`; `swamp`: `#4C763C` or `#6A7039` by Aktis's own gradient noise of x, z (scale 0.0225, threshold −0.1; not the game's patches) |
| `temperature`, `downfall`, `has_precipitation` | Colormap lookup; shader-pack uniforms |

Colormap lookup, in doubles as the game does: `t = clamp(temperature, 0, 1)`,
`d = clamp(downfall, 0, 1) · t`, pixel `((1 − t) · 255, (1 − d) · 255)` of the 256×256 map.
A missing colormap gives the plains colour. 26.3 jar: 67 biomes; plains grass `#91BD59`,
foliage `#77AB2F`, water `#3F76E4`; badlands grass `#90814D`; swamp water `#617B64`
(`biome_real.rs`).

### Block tags (`tags.rs`, M14 task 1)

`BlockTags::load(&stack, &BiomeColors::datapacks(save))` reads every
`data/<ns>/tags/block/<path>.json` (and the pre-1.21 `tags/blocks/`) of the client jar, id
`<ns>:<path>`, then of the save's datapacks in the same order as biomes. A file's `values`
are block ids, other tags (`"#ns:path"`) or `{"id": …, "required": false}`; ids without a
namespace get `minecraft:`. A datapack's file adds to the tag unless it sets
`"replace": true`. `blocks(id)` gives the tag's block ids with nested tags resolved (cycles
stop); `ids()` lists every tag. The app loads them with the world; the path tracer's
material overrides use them ([path-tracer.md](path-tracer.md)).

### Textures

`TextureArray::build_capped(stack, textures, max_size)` loads
`assets/<ns>/textures/<path>.png` for each location (use `referenced_textures(models)` to
collect them) into one RGBA8 sRGB array; `build` uses `DEFAULT_MAX_TEXTURE_SIZE` (128). Why
one array with a cap: ADR 0009.

| Rule | Detail |
|---|---|
| Layer 0 | `MISSING_LAYER`: Aktis' own 16 px magenta/black checker. Unknown, unreadable or bad-frame textures map to it (logged). |
| Layer size | Largest frame, rounded up to a power of two (minimum 16), **at most the cap** (`clamp_texture_size_cap`: 16–512, rounded down to a power of two). Smaller textures are scaled up nearest-neighbour. |
| Bigger than the layer | Scaled nearest-neighbour to a power-of-two square, then halved with the mip filter until it fits, so it equals that texture's own mip level. Counted in `downscaled()`; `natural_size()` is the size without the cap |
| Memory | `bytes()`; `texture_array_bytes(layers, size)` estimates it beforehand (1 250 layers: 104 MiB at 128 px, 416 MiB at 256 px) |
| Animation | `.png.mcmeta` `animation`: the layer holds the first frame (`frames[0]`, number or `{index}`, else 0). Frame size = `width`/`height`, default a square of the image's smaller side; frames run left→right, top→bottom. The other frames are in `animations()` (see "Animated textures"). |
| Mips | Full chain down to 1 px. 2×2 box filter in linear light; colour weighted by alpha so transparent texels don't darken edges; alpha averaged. |
| Alpha kind | Per layer from the original pixels: `Opaque` (all 255), `Cutout` (only 0/255), `Translucent` (anything between). Drives the opaque/cutout/translucent split in meshing. |

Upload layout: `mip_data(level)` holds all layers back to back, `(size >> level)²` texels
each, rows top to bottom; one `write_texture` per mip level.

`keeps_layers(&old)` (M22 task 1, prefix check since task 2): the same size, LabPBR maps
and mips, and every layer of `old` at the same index with the same name, pixels and alpha
kind, so geometry built against `old` draws right with this array uploaded.

`extended(stack, textures, images, max_size)` (M22 task 2): this array with the textures and
generated images (sign text, banners, heads…) it lacks appended as new layers, in name
order, so old layer numbers stay valid. Images already held are found by content
(`image_key`: size and a hash of the pixels) and keep their rects. `None` when the array has
LabPBR maps, when new layers would need a bigger layer size than the array's, or when the
size is past `max_size`; the caller then builds a fresh array (layers sorted by name).
Used by `MeshAssets::build_over` when a slide's blocks need new textures. Tests:
`keeps_layers_compares_names_and_pixels`, `an_extended_array_keeps_its_layers_and_appends`.

**Animated textures** (M20 task 2, `animation.rs`): `TextureArray::animations()` is an
`Arc<TextureAnimations>` with one entry per animated layer and array (albedo, `_n`, `_s`):
the play order and each used frame's mip chain, made exactly as the layer's own (same fit
and filter). The engines keep the `Arc` and write a layer again when its frame changes
(`aktis_render::textures::TextureAnimator`).

| Rule | Detail |
|---|---|
| Ticks | 20 per second (`TICKS_PER_SECOND`); `tick_at(time)` = ⌊time × 20⌋ (0 for negative or non-finite times). Frames change on whole ticks, as in the game |
| Play order | `frames` (indices or `{index, time}`), else every frame of the image in order; `frametime` (default 1) for frames without `time`; times are rounded, at least 1 tick. The order loops |
| Interpolate | `interpolate: true` mixes the frame with the next one by ticks into the frame ÷ its ticks, per byte of each mip level (`FrameState::step` / `steps`); the last frame blends towards the first |
| Not animated | One entry, or one frame repeated; entries naming a frame outside the image are dropped (logged) |
| Memory | `TextureAnimations::bytes()` (logged at build): vanilla's animated textures are a few MiB at 16–32 px |
| Not covered | The layer's alpha kind, the path tracer's light power per layer and the far terrain's colours come from the first frame |

Reference: the Minecraft wiki's "Resource pack" page (`.mcmeta` `animation` fields);
re-implemented, no game code read.

**Generated images** (M16, ADR 0034): `build_with_images(stack, textures, images,
max_size) → (TextureArray, Vec<PackedImage>)` also packs CPU-made `RgbaImage`s (sign text,
banner designs) into extra layers after the textures, several to a layer, and returns each
image's `PackedImage { layer, uv: [u0, v0, u1, v1] }` in input order.

| Rule | Detail |
|---|---|
| Layer size | Raised to the next power of two of the largest image side (within the cap), so text gets its full resolution; `natural_size()` includes it |
| Too big | An image bigger than the layer is halved (2×2 box in sRGB, `RgbaImage::halved`) until it fits |
| Packing | Tallest first, left to right on shelves; a 2-texel transparent gutter around each image, left out when the image plus gutter doesn't fit (an image filling a layer gets `uv` 0..1) |
| Mips and PBR | Same mip chain and alpha kind as textures; no PBR maps (`None` sources) |

`RgbaImage { width, height, rgba }` is the shared CPU image: `pixel` (transparent outside),
`set`, `blend` ("over" in sRGB) and `halved`; `read_image(stack, loc)` reads a texture's
first frame as one.

26.3 numbers: 1 249 referenced textures → 1 250 layers at **64 px** (because of
`block/straw_bed.png`; everything else is 16 or 32 px), 7 mips, 26 MiB, built in ~40–75 ms.
Vanilla has no LabPBR maps, so no PBR arrays are built.

### Fonts (`font.rs`, M16 task 2)

`Font::load(stack, Font::default_id())` reads `assets/<ns>/font/<id>.json` and its
providers, top of the stack first, the way the game builds a font: the first provider that
has a character wins.

| Provider | Read |
|---|---|
| `bitmap` | `file` (a texture under `textures/`), `ascent`, `height` (default 8), `chars` (rows of code points; `\0` and space are gaps). Glyph width = the rightmost non-transparent column + 1; scale = `height` / cell height; advance = floor(0.5 + width × scale) + 1; top = 7 − ascent |
| `space` | `advances`: characters with an advance and no bitmap |
| `reference` | Another font's providers, nested up to 8 deep |
| `unihex` | M21 task 12, see below |
| `ttf` | Skipped (logged); characters only it has show the missing glyph |

- A provider's `filter` is honoured for the default options (`uniform` off, `jp` off).
- The missing glyph is the game's placeholder: a 5×8 hollow box, advance 6.
- `unihex` (the game's Unicode fallback, M21 task 12): `hex_file` names a zip
  (`minecraft:font/unifont.zip` → `assets/minecraft/font/unifont.zip`) whose `.hex` files
  hold lines `<code point>:<hex digits>`, 16 rows of 8, 12, 16 or 24 columns (32, 48, 64
  or 96 digits), leftmost column in the highest bit. A glyph spans its leftmost to
  rightmost set column, or `left..=right` from a `size_overrides` entry
  (`from`, `to`, `left`, `right`) covering it; it draws 16 texels tall at scale 0.5
  (8 font px, top 0) and advances span ÷ 2 + 1 font px; an empty glyph has no picture
  and advances 1. The first definition of a character in the zip wins.
- The fallback holds ~57 000 glyphs, so `Font::load` reads none of them;
  `Font::load_for(stack, id, chars)` reads only the characters given that no earlier
  provider has (the renderer passes the world's sign and text display text) and packs
  them into one extra page. Lines of other characters are skipped after their code point.
- `Font::texel(bitmap, x, y)` reads a glyph's pixels from its page; `width(text)` sums
  advances.

### Dyes and banner patterns (`dye.rs`, `banner.rs`, M16 task 3)

`DyeColor` holds the 16 dye colours with their id (0–15), name, texture colour
(`texture_rgb`, used to tint banner layers) and text colour (`text_rgb`, sign text); numbers
from the game's published colour table.

- `banner_pattern_texture(stack, id)`: the pattern's `asset_id` from
  `data/<ns>/banner_pattern/<path>.json`, then `textures/entity/banner/<asset>.png`. An id
  the registry doesn't list is tried as an asset id itself (inline patterns); no texture →
  `NotFound`.
- `compose_banner(base, layers)`: each layer's mask (white with alpha) times its colour,
  blended over `entity/banner/banner_base` in order. The banner itself is the first layer
  (`minecraft:base` in the banner's colour).

### Skins (`skin.rs`, M16 task 4)

Player heads' skins. Nothing here touches the network: the app fills a `Skins` (ADR 0036).

| Item | Does |
|---|---|
| `decode_textures(value)` | A profile's `textures` property (base64 JSON `{"textures": {"SKIN": {"url", "metadata": {"model"}}}}`) → `SkinTexture { url, hash, slim }`. Only `http(s)://textures.minecraft.net/texture/<hash>` (letters and digits) is accepted; the URL is rewritten to `https` |
| `default_skin(id)` | One of the 18 `DEFAULT_SKINS` (slim then wide: alex, ari, efe, kai, makena, noor, steve, sunny, zuri) by Java's `UUID.hashCode` floor-modulo 18; wide Steve without a UUID |
| `Skins` | Skin images by texture hash, plus the textures looked up for a `SkinOwner` (UUID, or lowercase name) |
| `decode_skin(png)` | A downloaded or cached skin: square or 2:1, at least 64 px wide |
| `Skins::insert_prop_skin(key, image)` (M17 task 4) | A prop's skin file under its project-relative path; `prop_skins()` lists the keys, whose textures are always loaded with the world's assets |
| `skin_is_slim(image)` (M17) | Guesses Classic or Slim for a skin file without metadata: slim when the right arm's unused column (x 54–55, y 20–31 of a 64 px skin, scaled) is see-through; 2:1 skins are never slim |

### Equipment (`equipment.rs`, M17)

How worn armour is drawn on armor stands and players.

| Item | What it does |
|---|---|
| `EquipmentAsset::load(stack, id)` | `assets/<ns>/equipment/<path>.json` (1.21.2+): `layers.<type>` lists `{texture, dyeable: {color_when_undyed}}`; a layer's texture is `<ns>:entity/equipment/<type>/<path>`. A jar without the file falls back, for `minecraft:` materials, to `models/armor/<material>_layer_1` (`humanoid`) and `_layer_2` (`humanoid_leggings`), leather with its `_overlay` and undyed colour `#A06540` |
| `layers(kind)` | The layers of a layer type, bottom first; `EquipmentLayer::tint(dye)` = the item's `dyed_color`, else `color_when_undyed`, white for undyeable layers |
| `ArmorSlot` | Head, chest, feet → `humanoid`; legs → `humanoid_leggings` |
| `armor_asset(item, equippable)` | The item's `equippable` asset, else the vanilla material its id names (`golden_` → `gold`, `turtle_helmet` → `turtle_scute`); `None` for other items (other head items, such as a carved pumpkin, are drawn with their `head` item model, see render-core.md) |

Trims and the enchantment glint aren't drawn (maintainer, M17).

### Moon phases (`celestial.rs`, M12 task 10)

`MoonPhases::load(stack)` reads the moon's eight phase images (RGBA8, sRGB) for the path
tracer's night sky, top of the stack first like every texture:

| Source | Layout |
|---|---|
| 26.x | `textures/environment/celestial/moon/<name>.png`, `MOON_PHASE_FILES` in phase order: `full_moon`, `waning_gibbous`, `third_quarter`, `waning_crescent`, `new_moon`, `waxing_crescent`, `first_quarter`, `waxing_gibbous` (all eight needed) |
| Older | `textures/environment/moon_phases.png`: a 4 × 2 grid, phase 0 top left, row by row (`MoonPhases::from_grid`) |

`None` (logged) when neither is complete; the path tracer then draws a plain moon. Shader packs
use the same phases (`aktis_sp::sky::CelestialTextures`, packed into one 4 × 2 texture, M19
task 6).

`CloudMap::load(stack)` (M12 task 8) reads `textures/environment/clouds.png`
(`CLOUDS_TEXTURE`) into one byte per texel (255 where alpha ≥ 128); `is_cloud(x, z)`
repeats it both ways. `None` without the file (no clouds); `CloudMap::default()` is one
clear texel.

### LabPBR maps

Reference: LabPBR Material Standard v1.3 (shaderlabs.org wiki). For each albedo layer,
`TextureArray::build_capped` also looks for `<texture>_n.png` and `<texture>_s.png` in the
stack (highest pack first, like any asset). If **any** layer has a map, two more arrays with
the **same layer count, size and mip count** are built (`normal_mip_data(level)`,
`specular_mip_data(level)`, linear RGBA8, not sRGB); otherwise `has_pbr()` is false and
nothing extra is stored. `pbr_layer_counts()` gives (normal, specular) maps found; `bytes()`
includes the maps.

| Rule | Detail |
|---|---|
| Missing map | `DEFAULT_NORMAL` = (128, 128, 255, 255): flat, no AO, no depth. `DEFAULT_SPECULAR` = (0, 0, 0, 255): rough, F0 0 (plain diffuse, the vanilla look), no emission. The missing-texture layer gets the defaults too |
| Broken map | Unreadable PNG or bad `.mcmeta`: logged, treated as missing |
| Size | Fitted to the albedo layer size like albedo textures (nearest up; halved with the map's own filter if bigger). Maps never raise the layer size |
| Animation | The map's own `.png.mcmeta` picks its first frame and (M20) its play order; without one, an animated albedo's frame rectangles are cut at the same relative positions (scaled by map width ÷ albedo width) and play in the albedo's order |
| `_n` mips | Normals decoded, averaged as vectors and renormalized; AO and height averaged |
| `_s` mips | Smoothness averaged. F0: ≥ 2 metal texels (≥ 230) → the most common metal code (lowest on a tie); else the dielectric values averaged. Porosity/SSS averaged within the range ≥ 2 texels use (SSS on a tie). Emission averaged with 255 as 0; a result of 0 is stored as 255 |

**Decoders** (`decode_normal`, `decode_specular`), the reference for the shaders:

| Channel | Meaning |
|---|---|
| `_n` R, G | Normal x, y = v / 255 × 2 − 1, **DirectX convention**: +x = texture right (+u), +y = texture down (+v); z = √(1 − x² − y²) (x, y rescaled if longer than 1) |
| `_n` B | AO, linear: 255 = none, 0 = full |
| `_n` A | Height: 255 = surface, 0 = 25 % depth (not used yet) |
| `_s` R | Perceptual smoothness; roughness = (1 − R/255)² |
| `_s` G | 0–229: dielectric F0 = G/255. 230–237: `Metal` (iron, gold, aluminum, chrome, copper, lead, platinum, silver) with the spec's n, k per RGB channel (`Metal::n_k`, `Metal::f0`). 238–255: `AlbedoMetal` (255 per spec; 238–254 are unlisted and treated the same, as many shader packs do) |
| `_s` B | 0–64: porosity 0–1; 65–255: subsurface scattering 0–1 (neither used yet) |
| `_s` A | Emission 0–254 → 0–1; 255 = none |

## Open questions

- Which Minecraft versions to support first? **Decided for M1:** 26.3 only; older versions
  later.
- Other launchers. **Decided for M18 task 5:** MultiMC forks, CurseForge and the Modrinth
  App; `scan_dir` on a single instance now finds a moved `InstanceDir` too.
- A Modrinth profile that was never played, with several versions downloaded, is skipped:
  read the app's database (a SQLite dependency) if that turns out to be common?
- CurseForge's instance folder can be moved in its settings; only the default place is
  scanned on start, others need Add folder.
- One large texture sets the size of every layer (26.3: one 64 px texture makes the array 16×
  bigger than at 16 px). **Decided for M3** (ADR 0009): one array with a size cap. Packs
  mixing sizes still waste memory on small textures; size classes if that becomes a problem.
- Multi-axis element rotation order (X→Y→Z) is a guess; check the hanging sign in the viewport
  (not checked yet). Same for the overall look of `uvlock` and 22.5° elements.
- Weighted variants (grass, stone, sand…) pick different models than in-game at the same
  position. Is matching the game worth deriving its position hash? (Default: no; revisit if
  side-by-side comparisons matter.)
- Per-zip lock serialises parallel reads from one jar. Fine for M1; if loading becomes
  lock-bound, give each worker its own `ZipArchive` handle. (Default: revisit if profiling
  shows it; radius 8 builds assets in ~10 ms.)
- Should `pack_format` / `supported_formats` be checked against the game version? **Decided
  for M3:** warn only.
- Pack overlays (M18 task 8) aren't shown in the app (log only), and mod jars' overlays are
  ignored. (Default: add if a pack or mod needs it.)
- Default properties are guessed (see "Blockstates"). A block whose real default differs and
  isn't in the override list shows in the wrong state. Fix by adding an override when seen;
  reading the game's generated data reports would need the server jar. (Default: overrides.)
- How to load modded assets? **Decided for M18 task 6:** mod jars as sources between the
  jar and the packs; bundled jars aren't read.
- A mod's blocks drawn with its own code (block entity renderers, custom baked models) show
  as unknown. (Default: accept; nothing short of running the mod could draw them.)
- The mod list is read when instances are scanned, so a mod added while the app runs needs
  Rescan. (Default: accept.)
- Swamp grass patches use Aktis's own noise, so they don't line up with the game's. (Default:
  accept; matching needs the game's Perlin implementation and seed.)
- Resource packs can't change biome colours except through colormaps (as in the game).
  Datapacks inside a world's `datapacks` folder that are disabled in `level.dat` are still
  read. (Default: read all; check `DataPacks.Disabled` if it matters.)
- Normal maps decode 128 as +0.004 rather than exactly 0 (the usual v / 255 × 2 − 1), so a
  "flat" map tilts by ~0.2°. (Default: accept; invisible.)
- Packs in older LabPBR versions (F0 stored as √F0 before 1.3) or other PBR formats (old
  SEUS/"specular" layouts) are read as 1.3. (Default: 1.3 only.)
- Height (POM), porosity and SSS are loaded but not used. (Default: out of scope for M3.)
- Fonts: `ttf` providers aren't read, so characters only they cover show the placeholder
  box. (Decided M16 and M21: skipped.) The `unihex` advance (span ÷ 2 + 1) and "first
  definition wins" aren't checked against the game. (Default: accept; compare with a
  screenshot if text spacing looks off.)
- Item branches read only the components listed under "Item models" (no trims or bundle
  contents) and no game state. (Decided M16.)
- The display transform rotation order (`Rx · Ry · Rz`, Z applied first) follows the game's
  documented behaviour but isn't checked against an in-game screenshot yet (no test save
  with item frames or displays at the end of M4).
