# Glossary

| Term | Meaning |
|---|---|
| **Back project** | An open project that isn't in front: its state is kept on the CPU and its world unloaded until its tab is clicked (`tabs::BackProject`, ADR 0049). |
| **Update manifest** | `aktis-update.json`, attached to each release and signed with minisign: the version, notes and each package's file, size and SHA-256. Installed apps trust it only when the signature matches a key compiled into `aktis-update` (ADR 0057). |
| **Client jar** | The Minecraft Java Edition client (vanilla: `versions/<v>/<v>.jar`; Prism and MultiMC forks: `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar`; CurseForge: `Install/versions/<v>/<v>.jar`; Modrinth App: `meta/versions/<v>/<v>.jar`); a zip with vanilla assets. |
| **Game instance** | A game folder (`saves/`, `resourcepacks/`) plus the client jar of its version (`aktis_assets::GameInstance`). One per version for vanilla, one per instance or profile for the other launchers (Prism, MultiMC forks, CurseForge, Modrinth App). |
| **Flattening** | The 1.13 change (data version 1451) from numeric block ids to named block states. Aktis reads saves from 1.2 on: 1.13–1.17 chunks are converted to the 1.18+ layout (`aktis_world::legacy`, M18 task 7), older ones through a numeric id table (M22 task 8). |
| **McRegion** | The region format before 1.2 (`.mcr` files, `level.dat` `version` 19132). Not read; Anvil (`.mca`, 19133) is. |
| **Oversized chunk** | A chunk over 255 sectors (about 1 MiB compressed), which the game saves in its own `c.<x>.<z>.mcc` file next to the region; read since M18 task 8 (`region.rs`). |
| **Mod jar** | A jar in a game folder's `mods/` (Fabric, Forge, NeoForge, Quilt). Aktis reads only its `assets/` and `data/`, between the client jar and the resource packs (M18 task 6); it never runs mod code. |
| **Game folder** | The folder holding `saves/` and `resourcepacks/` (vanilla root, a Prism or MultiMC instance's `.minecraft`/`minecraft`, or the CurseForge instance or Modrinth profile folder itself). |
| **Resource pack** | Zip or folder that overrides assets (textures, models, blockstates). |
| **Pack format** | Resource-pack format version (`major.minor` since 1.21.9, e.g. 26.3 = 97.1). Packs declare the range they support in `pack.mcmeta`; the game's is in the client jar's `version.json`. |
| **Pack overlay** | A sub-folder of a resource pack, listed under `overlays.entries` in `pack.mcmeta` with a format range, whose files replace the pack's own when the game's format is in range (M18 task 8). |
| **Asset stack** | Ordered list of sources (jar at the bottom, packs above); the top wins. |
| **Asset path** | Zip-style path of a file inside a jar or pack, e.g. `assets/minecraft/blockstates/stone.json`. |
| **Blockstate** | JSON mapping a block's property values to models (`assets/<ns>/blockstates`). |
| **Strings table** | The UI's text for one language: `strings::Strings`, one field per string; English is `strings/en.rs`, read with `tr()` (M21 task 9). |
| **Variant / multipart** | The two blockstate forms: pick one model by matching properties, or add one model per matching condition. |
| **Block model** | JSON describing cuboid elements and texture faces (`assets/<ns>/models`). |
| **Item definition** | `assets/<ns>/items/<id>.json` (1.21.4+): a tree of nodes (model, composite, condition, select, range dispatch, special) choosing an item's model(s) (`aktis_assets::ItemDefinition`). |
| **Special item renderer** | A renderer the game codes for an item instead of a model file (an item definition's `special` node: chests, banners, heads, shields, tridents, pots, conduits, copper golem statues). Aktis builds their geometry from its block-entity models (`aktis-render`, `mesh/special_item.rs`). |
| **Copper golem statue** | The block a copper golem turns into when it fully oxidizes: the golem's body in one of four poses (`copper_golem_pose`: standing, sitting, running, star), in its copper stage. |
| **Display transform** | A model's per-context `display` rotation/translation/scale (item frame = `fixed`, item display modes, hand, ground…) (`aktis_assets::ItemTransform`). |
| **Generated item model** | A model whose parent chain ends in `builtin/generated`: its `layerN` sprites are extruded into a 1/16-thick model. |
| **Display entity** | A block display or item display: an entity that shows a block state or an item with a free transformation (scale, rotation, translation); drawn by `aktis_render::mesh::mesh_entities`. |
| **Painting variant** | A painting's size and picture (`data/<ns>/painting_variant/<id>.json` in the jar; `aktis_assets::PaintingVariant`). |
| **Special renderer** | An item drawn by code in the game rather than from asset JSON (chests, banners, heads…); Aktis doesn't draw them as items yet. |
| **Block entity** | Extra data a block keeps in its chunk (`block_entities`: sign text, banner patterns, a head's owner…); Aktis reads the ones that change a block's look (`aktis_world::BlockEntity`) and meshes them with `aktis_render::mesh::mesh_block_entities` (M16). |
| **Text component** | The game's styled-text format (text, colour, bold, italic…, with children), stored as NBT or JSON; sign lines are text components (`aktis_world::TextSpan`). |
| **Generated texture** | An image Aktis draws on the CPU (sign text, a banner design) and packs, several to a layer, into the shared texture array (ADR 0034). |
| **Custom head** | A player head whose profile carries only a `textures` property naming a skin (no real player), used as decoration; shown with that skin once it's cached (ADR 0036). |
| **Default skin** | One of the 18 skins in the jar (`entity/player/{slim,wide}/<name>`) the game shows for a player without a skin, picked by the UUID's hash (`aktis_assets::default_skin`). |
| **Banner pattern** | A layer of a banner: a white mask (`textures/entity/banner/<id>.png`) tinted with a dye colour; listed in `data/<ns>/banner_pattern/` (`aktis_assets::compose_banner`). |
| **Baked quad** | A model face after resolving textures and applying all rotations: 4 corners, UVs, texture, tint, cullface (`aktis_assets::BakedQuad`). |
| **Biome** | A region's climate and colours (`minecraft:plains`…), stored per 4×4×4 block cell in each chunk section and defined by `data/<ns>/worldgen/biome/<id>.json` (`aktis_world::BiomeMap`, `aktis_assets::BiomeColors`). |
| **Colormap** | A 256×256 image (`textures/colormap/grass.png`, `foliage.png`, `dry_foliage.png`) looked up by a biome's temperature and downfall to colour grass and leaves. |
| **Tint kind** | Which colour a tinted face takes: grass, foliage, dry foliage, water, or a fixed colour (`aktis_render::mesh::TintKind`). |
| **Biome blend** | Averaging a tint over the biomes in a square around each block (radius 0–7, default 2) so biome edges fade (`aktis_render::mesh::BiomeTinting`). |
| **Pane** | One dockable part of the workspace (Project, Views, Inspector, Renders or Timeline, viewport), shown as a tab (`layout::Pane`, ADR 0048). |
| **Document package** | On macOS, a folder Finder shows as one file because an installed app declares its extension a package type; `.aktis` project folders are one (ADR 0047). |
| **Unihex** | A font provider holding the game's Unicode fallback glyphs as hex text in a zip (`unifont.zip`); Aktis reads only the characters a world's text uses (`Font::load_for`, M21 task 12). |
| **Unknown block** | A block state without a blockstate file or model (modded, or newer than the jar); marked with a magenta-black cube or hidden. |
| **Live reload** | Re-reading chunks the game saves while Aktis shows the world (`[world] watch`, `aktis_world::RegionWatcher`). |
| **Cullface** | Face direction whose neighbour, if it fully covers it, hides the face. |
| **uvlock** | Blockstate flag: keep textures world-aligned when the model is rotated. |
| **Texture array** | One GPU texture with many same-sized layers; Aktis puts every block texture in one (`aktis_assets::TextureArray`). |
| **Texture size cap** | Largest layer size of the block texture arrays ("Max texture size", default 128 px); bigger pack textures are scaled down to it (ADR 0009). |
| **Mip / mip level** | Pre-shrunk copy of a texture (½, ¼ … size) used when it is drawn small, to avoid shimmering. |
| **BRDF** | How a surface reflects light from one direction into another; Aktis uses GGX specular + Fresnel-weighted Lambert diffuse (`aktis_pt::brdf`, ADR 0010). |
| **GGX** | Microfacet distribution for rough specular reflection (Trowbridge–Reitz); its alpha is LabPBR's roughness. |
| **MIS** | Multiple importance sampling: combining two ways of finding a light (here: sampling the sun disk, a glowing quad or an image sky, and sampling the BRDF) with weights, so each path counts once and sharp highlights stay low-noise. |
| **Tangent frame** | Per-quad directions of increasing texture u (T) and v (B) plus the face normal (N); places a normal-map normal on the surface (`aktis_pt::shading`). |
| **Shading normal** | The normal used for lighting, from the normal map; the geometric normal (the face's own) still decides ray offsets and what is above the surface. |
| **F0** | Reflectance of a surface seen straight on; LabPBR `_s` green stores it for dielectrics (0–229) or picks a metal (230–255). |
| **Perceptual smoothness** | LabPBR `_s` red; roughness = (1 − smoothness)². |
| **LabPBR** | Common PBR convention for resource packs: `_n` (normal + AO + height) and `_s` (smoothness, F0/metal, porosity, emission) textures. |
| **Region file** | `.mca` file holding 32×32 chunks of a world. |
| **NBT** | Minecraft's binary tag format, used for chunks and `level.dat`. |
| **Section** | 16×16×16 part of a chunk with a block-state palette. |
| **Palette** | Per-section list of the block states used; blocks store indices into it. |
| **Data version** | Number identifying the save format (26.3 = 5023), in `level.dat` and every chunk. |
| **Chunk status** | Generation stage of a chunk; only `minecraft:full` chunks are complete. |
| **Structure file** | A build saved outside a world: vanilla `.nbt` (structure blocks), Sponge `.schem` or Litematica `.litematic`; Aktis opens one as the world, at (0, 64, 0) on a grass floor (`aktis_world::structure`, `[world] structure`, M18, ADR 0040). |
| **Clip box** | A cutaway box (`[clip]`, `aktis_scene::Clip`, M18, ADR 0039): blocks outside it are hidden in every engine, without reloading, and cast no shadow; corners in whole blocks, animatable. |
| **Chunk slot** | The range a chunk column holds in an engine's pooled GPU buffers (preview pages, path-tracer quad, brick and list pools, shader-pack pages), so a live reload can replace that chunk alone (`aktis_render::pool::RangeAlloc`, M22, ADR 0051). |
| **Chunk set** | A free-shape selection: any set of chunks painted on the map, loaded in place of the centre and radius square; `[world] chunks` row runs (`aktis_world::ChunkSet`, M18, ADR 0038). |
| **Waterlogged** | A block that also holds water (`waterlogged=true`, or always for seagrass/kelp); the preview draws water around it. |
| **Pass (opaque / cutout / translucent)** | Group of quads drawn the same way: no transparency, alpha-tested, or blended. |
| **Face culling (meshing)** | Skipping a block face that a neighbouring block hides completely. |
| **Preview** | Aktis' rasterized fly-through engine (`aktis_render::preview`), the default viewport in M1. |
| **Reverse-Z** | Depth buffer trick: near = 1, far = 0, for better precision with float depth. |
| **Mesh origin** | World block position that vertex position 0,0,0 stands for (the selection's min corner). |
| **Block grid** | Aktis' loaded selection: sections of interned block-state ids (`aktis_world::BlockGrid`). |
| **Selection** | Block-coordinate box chosen for rendering. |
| **Detail area / detail radius** | The part of the selection loaded block by block, in chunks around the centre (M8; the Project panel's former Radius). |
| **Far terrain / far radius** | Terrain beyond the detail area, loaded only as a column heightfield and drawn coarser with distance, out to the far radius in chunks (M8, ADR 0019). |
| **LOD (level of detail)** | Drawing far things with less data. Far-terrain levels L0–L4 keep one column per 1, 2, 4, 8 or 16 blocks square. |
| **Heightmap (chunk)** | Per-column highest-block heights saved in each chunk (`Heightmaps`: `WORLD_SURFACE`, `MOTION_BLOCKING`, `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`); far terrain is read from them. |
| **Map tile** | One region file (32 × 32 chunks) read as top-down columns for the chunk map, at the far-terrain level that matches the zoom (`aktis_world::map::MapRegion`, M18). |
| **Memory budget** | The most memory a load may use (Auto = 50 % of RAM); over it, the detail radius shrinks (M8, ADR 0020). |
| **Re-centring** | Loading a new detail area around the camera in the background when it flies out of the current one (M8). |
| **Scene** | Camera, sun, sky and fog settings: plain, serializable, animation-ready data. |
| **Engine** | A rendering backend implementing `RenderEngine` (Path Tracer, Shader Pack). |
| **One-shot / progressive engine** | An engine whose `render` produces a finished frame (Preview), or adds one sample pass to an accumulation that refines over many frames (Path Tracer). |
| **Accumulation** | A progressive engine's running sum of samples for the current scene, size and world; reset when any of them change. |
| **Camera rig** | A camera placed relative to the mesh origin for one image size (`aktis_render::camera::CameraRig`): matrices for rasterizing and rays for tracing. |
| **Quad grid** | The path tracer's acceleration structure: the mesher's quads sorted into bricks and cells (`aktis_pt::accel::QuadGrid`, ADR 0007). |
| **Brick** | 8×8×8 cells of the quad grid with an occupancy mask; empty bricks are skipped in one step. |
| **DDA** | Grid walk that visits, in order, every cell a ray passes through (Amanatides–Woo). |
| **Albedo view** | The path tracer's debug view: the preview's colours (texture × tint × face lighting), traced one ray per pixel, to check geometry against the preview. |
| **DXC / FXC** | Microsoft's shader compilers that DX12 uses through wgpu. DXC (`dxcompiler.dll`) is the current one, which Windows builds ship (ADR 0055); FXC is the old one, built into Windows, and wgpu's fallback without DXC. It is much slower on big shaders. |
| **OIDN** | Intel Open Image Denoise: a trained denoising filter (native library) for path-traced images; the `denoise` feature (on by default) links it (ADR 0011, ADR 0024). |
| **AOV / denoiser features** | Arbitrary output variables: per-pixel images other than the colour. The path tracer accumulates first-hit albedo and normal, which guide the denoiser (OIDN) to keep edges and textures. |
| **VideoToolbox / Media Foundation** | The video encoding APIs built into macOS and Windows. The ffmpeg that releases ship encodes H.264/H.265 through them (`h264_videotoolbox`, `h264_mf`, …) instead of x264/x265 (ADR 0024). |
| **Next event estimation (NEE)** | Sampling a light directly (a shadow ray to the sun, or to a point on a glowing quad) at every hit instead of waiting for a random bounce to find it. |
| **Fresnel** | How much light a smooth surface reflects at a given angle (the rest is transmitted); grows towards grazing angles, 2 % for water at normal incidence. |
| **Moon phase** | Which part of the moon is lit, 0–7 in Minecraft's numbering (0 full, 4 new); `night.phase`, or from the date with a sun from time (`Scene::moon_phase`). |
| **Medium / Beer–Lambert** | What a ray travels through (air or water); inside an absorbing medium light falls off as `exp(−σ · distance)` per colour channel. |
| **Height fog** | Fog whose density falls off exponentially with height above a base level (`scene.fog`); thick in valleys, thin on hilltops. |
| **Fog layer** | A horizontal band of fog (`scene.fog.layers`, M12): densest at its height and thinning as a Gaussian above and below, added to the height fog. |
| **Free-flight sampling** | Choosing where a ray first interacts with a medium, with probability equal to the light that gets that far (the transmittance). |
| **Henyey–Greenstein (HG)** | A phase function: how a medium scatters light by angle; g > 0 mostly forward (glow around the sun), 0 evenly. |
| **Alias table** | A table that picks one of n items with given probabilities in constant time (Vose's method); the path tracer picks glowing quads by power with it (ADR 0012). |
| **Russian roulette** | Ending low-contribution paths at random and boosting the survivors, so results stay unbiased while paths stay short. |
| **Exposure (EV)** | Brightness scale in stops: radiance × 2^EV before tonemapping. |
| **Tonemapper** | Curve mapping unbounded radiance to 0–1 display values: ACES fit (default, a filmic shoulder), AgX, Hable, Reinhard or none; `[post] tonemapper` (M15). |
| **EXR copy** | `renders/NNNN.exr` beside a path-traced Image render: its radiance before the tonemapper, so later exports can use any format (M15). |
| **Progress snapshot** | An 8-bit PNG of an Image render saved every N samples while it runs (`renders/NNNN_s0064.png`, M15). |
| **Render pass** | An extra image the path tracer accumulates beside the beauty with Passes on: sun, sky and block light, emission, depth (plus albedo and normal from the features); saved as EXR layers (M15), shown alone with Render › Show and written as PNGs with Pass PNGs (M21). |
| **Light group** | The light from one source (sun and moon, sky, glowing blocks), accumulated separately so the finished image can be remixed with a strength and colour per group (`[post.light_groups]`, M15). |
| **Frame budget** | GPU time the viewport may spend on path-tracer passes per displayed frame (12 ms, M15). |
| **Nishita sky** | Physically based sky (Nishita et al. 1993): sunlight scattered once by air (Rayleigh), aerosols (Mie) and absorbed by ozone, integrated through a spherical atmosphere. Shown as "Physical"; gives real twilight. Baked into a lookup table (M12). |
| **Wave normal** | The tilted surface normal of wavy water: the slope of a noise height field (`waves.wgsl`), used for reflection and refraction while the surface itself stays flat (M13, ADR 0027). |
| **Clarity** | How deep water takes on its colour, in blocks: light through `clarity` blocks of water is filtered by exactly the water colour (σ = −ln(colour)/clarity; M13). |
| **Murk** | Scattering inside water, per block; makes sunbeams visible under water in the path tracer (M13). |
| **Water plane** | An endless, bottomless water surface at a set level that reaches the horizon, everywhere or only outside the loaded area and far terrain (M13). |
| **HDRI / light probe** | A high-dynamic-range image of the whole surroundings (`.hdr`, `.exr`), used as a sky that lights the scene (M12). Stored as an equirectangular panorama or as a light probe (angular map: the whole sphere in a disc). |
| **Importance sampling (sky)** | Picking light directions in proportion to the sky image's brightness (a 2D CDF), so small bright parts such as a sun in an HDRI are found by shadow rays instead of by chance (M12). |
| **Preetham sky** | Analytic clear-sky model (Preetham, Shirley, Smits 1999): sky colour from sun position and turbidity. |
| **Turbidity** | Haze of the atmosphere (2 very clear … 10 very hazy): a whiter sky and dimmer, redder sun. |
| **Air mass** | How much atmosphere sunlight crosses relative to an overhead sun (≈38 at the horizon). |
| **Transmittance** | Fraction of light (per colour channel) that gets through along a ray: 0 behind an opaque block, partly coloured through glass or water. |
| **Band (dispatch)** | A horizontal strip of the image traced by one GPU submission; passes are split into bands to keep each submission short. |
| **TDR** | Windows' GPU watchdog (Timeout Detection and Recovery): resets the driver if one GPU job runs longer than ~2 s. |
| **spp** | Samples per pixel, accumulated progressively by the path tracer. |
| **Shader pack** | OptiFine/Iris package of GLSL programs (`shaders/`) that defines a real-time pipeline. |
| **Warm-up** | Frames a real-time engine (Shader Pack) renders for a still view before its image counts as finished, so temporal effects (TAA, accumulated clouds) settle; 16 by default (`RenderEngine::warm_up`). |
| **Program (shader pack)** | One named stage such as `gbuffers_terrain`, `shadow`, `composite1`, `final`. |
| **colortex / depthtex / shadowtex** | Named render targets that shader-pack programs read and write. |
| **Shadow pass / shadow map** | The first step of a shader-pack frame: the world drawn from the light's view by the `shadow` programs into `shadowtex0/1` (depth) and `shadowcolor*`, which later programs sample to decide what's in shadow. |
| **Hardware shadow filtering (PCF)** | GL's depth-compare mode with a linear filter (`shadowHardwareFiltering`): four shadow-map texels are compared and the results blended, so shadow edges are soft. Aktis does the same four compares in the shader (ADR 0017). |
| **SPIR-V** | Intermediate shader format; GLSL is compiled to it, then translated to MSL/HLSL/WGSL. |
| **ADR** | Architecture Decision Record, in `docs/decisions/`. |
| **Shader-pack census** | `aktis-sp/tests/pack_census.rs`: runs every stage of a real shader pack through glslang, naga and the backends and reports how far each gets (M5). |
| **Program (shader pack)** | One named step of a pack's pipeline (`gbuffers_terrain`, `composite1`, `final`): its `.vsh`/`.fsh`/… stage files in a dimension folder (`aktis_sp::programs`). |
| **Program fallback** | The program used when one is missing or disabled: `gbuffers_water` → `gbuffers_terrain` → `gbuffers_textured_lit` → `gbuffers_textured` → `gbuffers_basic`. |
| **Dimension folder** | The folder of a pack holding one dimension's programs (`world0` = overworld), from `dimension.properties`. |
| **Shader-pack option** | A `#define` or `const` line a pack's settings menu changes (`aktis_sp::options`). |
| **Option menu (shader pack)** | A pack's settings screens from `shaders.properties` (`screen`, `screen.<NAME>`, `sliders`, `profile.<NAME>`) with labels from `lang/en_us.lang` (`aktis_sp::menu`, M19). |
| **Compute program (shader pack)** | A pack's `.csh` file, run as a GPU dispatch before its pass's full-screen program (`composite.csh`, `composite_a.csh` …); sized by `workGroups` or `workGroupsRender` (M19, ADR 0042). |
| **Image (shader pack)** | A texture a program writes (or reads) by pixel: `colorimgN` (a colour buffer), `shadowcolorimgN`, or a custom image declared as `image.<name>` in `shaders.properties` (M19, ADR 0042). |
| **Profile (shader pack)** | A named set of option values a pack offers (`profile.LOW = …`), such as a quality level; "Custom" when the values match none. |
| **Border fog** | A shader pack's fog that fades terrain into the sky near the render distance (`far`), so the edge of the loaded world doesn't show (Complementary's `DoBorderFog`). |
| **Custom texture** | An image a shader pack names in `shaders.properties` (`texture.<stage>.<sampler>=path.png`, `customTexture.<name>`, `texture.noise`) that a sampler reads instead of its usual texture; filtering from the file's `.mcmeta`. The value is a PNG in the pack, a raw file with its format and size, a resource location (`namespace:path`, from the world's assets) or the block atlas. |
| **Custom uniform** | A value a pack computes from built-in inputs with an expression in `shaders.properties` (`uniform.float.timeAngle=…`). |
| **Standard macros** | The `MC_*` / `IRIS_*` macros a pack's shaders and properties see (`aktis_sp::macros`). |
| **Patcher** | The step that rewrites a pack's preprocessed legacy GLSL into core GLSL with explicit bindings and locations (`aktis_sp::compile`, ADR 0014). |
| **Program layout** | The resources and interface a program's stages share: uniform block members with offsets, texture/sampler bindings, vertex input and varying locations (`aktis_sp::compile::ProgramLayout`). |
| **Directive comment** | A comment a pack uses to tell the engine something: `/* DRAWBUFFERS:01 */`, `/* RENDERTARGETS: 0,3 */`, `const int colortex0Format = RGBA16;` inside a comment. |
| **Block light / sky light** | The game's two light levels per block, 0–15: from glowing blocks, and from the sky (the maximum, regardless of time of day). Saved per section as `BlockLight` / `SkyLight` (`aktis_world::Light`); shader packs get them as the lightmap coordinates. |
| **Atlas** | One 2D texture holding every block texture as a tile; shader packs sample it (`gtexture`) and use `atlasSize` and `mc_midTexCoord` (`aktis_sp::atlas`, ADR 0015). |
| **`mc_Entity`** | The vertex input carrying a block's id from the pack's `block.properties` (−1 if unlisted) and its render type (−1 block, 1 fluid). |
| **Quad origin** | The block a meshed quad came from (position, kind, state), recorded by the mesher for the shader-pack engine (`aktis_render::mesh::QuadOrigin`). |
| **`sunAngle`** | The game's time of day as a fraction: 0 sunrise, 0.25 noon, 0.5 sunset, 0.75 midnight; Aktis derives it from the sun's altitude and side of the sky (ADR 0016). |
| **`chunkOffset`** | The offset from the mesh origin to the camera; added to pack vertices so `gl_Vertex` is camera-relative, as in Iris. |
| **Colour buffer (`colortexN`)** | One of a pack's 16 render targets, with a main and an alt texture that passes read from and write to in turn ("ping-pong"; `aktis_sp::runner`). |
| **Draw buffers** | Which colour buffers a program's outputs go to (`DRAWBUFFERS:045`, `RENDERTARGETS: 0,4,5`). |
| **Timeline** | A project's animation: fps, duration, in/out range and its tracks (`aktis_scene::timeline`, Planned, M7). |
| **Track** | The keys of one animatable property (`camera.position`, `sun.altitude`…), with its stopwatch (on/off). |
| **Keyframe (key)** | A property's value at a time (seconds) plus the interpolation mode for the segment to the next key: step, linear, smooth, ease or (M20) Bézier. |
| **Bézier handle** | A key's optional `in` or `out` control point, an offset `(dt, dv)` from the key that shapes a Bézier segment (M20, ADR 0044); aligned handles keep one slope through the key. |
| **Animated texture** | A block texture whose `.png.mcmeta` has an `animation` section: frames in one image played on game ticks (20 per second); since M20 they follow the timeline clock (`aktis_assets::TextureAnimations`). |
| **Graph editor** | The Timeline tab's second view (M20): each keyed track drawn as value curves over time, with keys and Bézier handles to drag. |
| **Stopwatch** | A track's on switch in the timeline; while on, editing that property at the playhead sets a key (auto-key). |
| **Playhead** | The current time on the timeline; the viewport shows the scene evaluated there. |
| **Spatial path** | The curve the camera position follows through its keys (centripetal Catmull-Rom); "constant speed" re-times it by arc length. |
| **Frame clock** | Time, frame duration and frame index passed to engines with each frame (`aktis_render::FrameClock`, M7). |
| **Render job** | A snapshot of everything one render needs (world, packs, engine settings, scene, timeline, output), waiting in the **render queue**; an animation or a still. |
| **Path overlay** | The camera path drawn over the preview (line through every frame, dots at position keys); screen only, never rendered into images. |
| **Frame guide** | Darkened bars in the viewport outside the canvas's aspect, showing what a render will frame. |
| **Output resolution** | Before M9 task 6, the pixel size renders had (`[output]` width × height); now the canvas. Formerly: the viewport too with Render size = Output. |
| **Render job** | One animation (frames in to out) or still rendered offscreen at the output resolution to PNG files, from a snapshot of the project taken when it starts. |
| **Render size** | Before M9 task 6: whether the viewport rendered at the output resolution or at its own pixel size; replaced by the Preview scale. |
| **Composition guides** | Lines over the canvas frame (rule of thirds, golden ratio, centre cross); Video adds the action-safe (93 %) and title-safe (90 %) areas. Never in saved images. |
| **App bundle** | macOS app folder `Aktis.app` (`Contents/Info.plist`, `MacOS/`, `Resources/`) that Finder shows as one app; releases ship it in a `.dmg` (ADR 0021). |
| **Ad-hoc signature** | A code signature with no certificate (`codesign --sign -`). Apple Silicon needs one to run code, but Gatekeeper still warns because it names no developer (ADR 0021). |
| **Home screen** | The screen the app opens on (M9 task 4): recent projects, New Image, New Video, Open…, the Minecraft library (ADR 0022). |
| **Start from** | In the New Project dialog: a recent project whose world, packs, engine settings and lighting the new project takes (not its camera, timeline or views). |
| **Autosave** | A copy of a project with unsaved changes, written every 30 s to `.autosave.toml` in its folder (untitled: `untitled.autosave.toml` in the settings folder) and offered for recovery when newer than the file (M9 task 9). |
| **Continue card** | The open project at the top of Home, with Continue to return to its workspace. |
| **Image project / Video project** | A project's mode (`[project] mode`, M9), fixed at creation: an Image project makes stills (render history, Views); a Video project makes animations (timeline, Deliver page). |
| **Project folder** | `<Name>.aktis/`: a project's file (`project.aktis.toml`) and thumbnail (M9), plus its renders, exports, queue and autosave (Planned). |
| **Minecraft library** | The install folders and per-instance resource and shader pack lists shared by every project (`recent::Library` in `app.ron`, M9). |
| **Recent projects** | The list of recently opened or saved projects in `app.ron` that the Home screen shows (`recent::Recents`, M9). |
| **Canvas** | A project's image size in pixels (`[canvas]`, M9), changed from the header's canvas chip; replaces the output resolution. Video canvases have even sides. |
| **Workspace** | The layout for the open project, one per mode (M9, Planned). |
| **Preview samples** | The few samples per pixel the viewport's path tracer renders once the camera stops (Render › Preview, 16 by default), before Render asks for the full target (ADR 0056). |
| **Full render** | The viewport's path tracer going on past the preview samples to the target for the current view, after the Render button; any view change ends it (ADR 0056). |
| **Preview scale** | The fraction of the canvas (25 / 50 / 100 %) the viewport's engines render at (M9 task 6); replaces Render size. |
| **View** | A saved camera position in an Image project, shown in the left panel (M9 task 8), with a small picture (M21 task 2). |
| **Template** | A project's settings saved under a name (File › Save as Template…, M21 task 3) as a project folder in the settings folder's `templates/`; the New Project dialog's Start from lists them. |
| **Variant (Image)** | A saved sun, sky and fog in an Image project (`[[variants]]`, M21 task 1); Render variants renders the current view once per variant. Not the blockstate "variant". |
| **Render history** | An Image project's last renders (20, plus pinned ones) in `renders/`, shown as the Renders strip with A/B compare (M9 task 8). |
| **Deliver page** | The Video workspace's page for output presets, destination and the render queue (M9 task 7). |
| **Animate page** | The Video workspace's page for the viewport, transport bar and timeline (M9 task 7). |
| **Inspector** | The right panel's Camera, Light, Render and Post tabs; in Video projects ◆ beside a field keys it at the playhead (M9 task 7). |
| **Transport bar** | Play controls and key navigation under a Video project's viewport (M9 task 7). |
| **Output preset** | A named format and quality on the Deliver page: Web, Small, Archive, Edit, Frames. |
| **Graphite** | The app's only theme (ADR 0023): dark, flat, square, one off-white accent; defined in `aktis-app/src/theme.rs`. |
| **Banner** | ΑΚΤΙΣ, the Greek word ἀκτίς ("ray") in capitals, set in GFS Didot at the top of Home, and small in the workspace bar. |
| **Depth of field (DoF)** | Blur of what lies off the focus plane, from a camera lens with an opening; the path tracer's thin lens (M11, ADR 0025). |
| **Thin lens / aperture / focus distance** | Lens model whose rays start on a disk of radius *aperture* (blocks) round the eye and meet on the plane *focus distance* blocks ahead; aperture 0 = pinhole. |
| **Bokeh / aperture shape / lens mask** | The look of out-of-focus bright points, which take the lens opening's shape; a lens mask is a 256² weight image of that opening, importance-sampled by the path tracer (M11). |
| **Lens shift** | Moving the image window off the view axis (an off-axis projection), in image heights; verticals stay vertical with a level camera (M11). |
| **Orthographic / projection** | A projection maps directions to the image (`camera.projection`). Orthographic: parallel rays from the camera's plane, a fixed view height in blocks, no perspective, so parallel edges stay parallel (M11). |
| **Fisheye / stereographic** | Wide projections where the angle from the view direction grows with the distance from the image centre: evenly (equidistant fisheye) or as 2·atan (stereographic, which keeps shapes); up to 360° (M11, path tracer only). |
| **Equirectangular / panoramic slot** | 360° panoramas: equirectangular maps longitude and latitude evenly onto a 2:1 image (the usual 360° photo format); a panoramic slot is 360° across and perspective up and down (M11, path tracer only). |
| **ODS (omni-directional stereo) / eye separation** | VR 360° stereo: one equirectangular panorama per eye, whose rays start half the eye separation beside the camera, sideways from each direction, meeting at the poles; stacked = left eye on top (M11, path tracer only). |
| **Motion blur / shutter angle** | Smear of what moves while the shutter is open; the shutter angle is how long it stays open, in degrees of a frame (180° = half, the film look). The path tracer picks a random time per sample between camera snapshots (M11). |
| **Isometric** | An orthographic view from a compass corner at 35.26° down, where a block's three edges look equally long and 120° apart; the Camera tab's NE/NW/SE/SW presets (M11). |
| **Material override** | A `[[materials]]` entry that gives a block, block tag or group its own emission, smoothness, metalness, index of refraction, refraction or subsurface value; it wins over the LabPBR map for the fields it sets (M14, path tracer only). |
| **Block tag** | A named list of blocks (`#minecraft:leaves`) from `data/<ns>/tags/block/` in the jar or a datapack; tags may include other tags (`aktis_assets::BlockTags`). |
| **Material group** | One of Aktis's built-in block groups (Glass, Leaves, Plants, Ores, Metal blocks), matched by name rules (`aktis_scene::MaterialGroup`). |
| **Index of refraction (IOR)** | How strongly a material bends light entering it (air 1, water 1.33, glass 1.52); also sets a dielectric's reflectance at normal incidence, ((n − 1)/(n + 1))². |
| **Transmissivity cap** | Render › Tint cap: divides tinted glass's absorption, so light through it gets brighter (1 = physical; from Chunky's setting of that name). |
| **Subsurface scattering** | Light entering a surface and leaving elsewhere; Aktis's thin version lets a share of light through to a block's back side, tinted by its colour (leaves, plants). |
| **Light block / light grid** | Glowing quads grouped by block, sampled as one light; the light grid is a uniform grid whose cells list the light blocks near them, weighted by power ÷ squared distance (M14). |
| **Far gap / span** | An air gap under a far column's ground that open air reaches (an overhang, arch, cave mouth or the air under a canopy); up to three per column in rings L0–L2 cut it into solid spans, the boxes every engine draws (M22, ADR 0052). |
| **Far light / far grid** | A far column whose top block glows, sampled as one light on its top face; the far grid is a 2D grid of one cell per chunk listing the far lights near it (M22). |
| **Caustics** | Light focused by refraction or reflection (bright patterns under water or glass); the path tracer renders them in the High sun mode. |
| **Render dump** | A path-traced frame's sample sums saved to a `.dump` file, so the render can go on later or be merged with dumps rendered elsewhere (M15, ADR 0032). |
| **Seed offset** | The first sample index a render traces; renders of one image with different offsets trace different samples, so their dumps can be added. |
| **Project hash** | A hash of the project settings that change a render's samples (not post, spp or output), stored in dumps; only dumps of the same hash continue or merge. |
| **Adaptive sampling** | Stopping a pixel once its estimated noise (standard error of its mean luminance) is below a threshold, so samples go where the image is still noisy. |
| **Tile (core, render rectangle)** | A part of an image the path tracer renders on its own when the whole is too large for the GPU; its core is the pixels it contributes, its render rectangle the core plus a margin for the denoiser (M15, ADR 0033). |
| **Streamed frame** | A tiled PNG or EXR frame written to its files tile by tile (`TileStream`): a PNG a row of tiles at a time, an EXR as tiles; never whole in memory (M22 task 7, ADR 0050). |
| **Equipment asset** | `assets/<ns>/equipment/<id>.json` (1.21.2+): the texture layers worn armour is drawn with, per layer type (`humanoid`, `humanoid_leggings`, …); an armour item names one through `equippable.asset_id` (`aktis_assets::EquipmentAsset`, M17). |
| **Temporal denoising** | Blending each denoised animation frame with the previous one, moved to where the camera now sees it (reprojection), so the denoiser's blotches don't shimmer (M20 task 5, ADR 0045). |
| **Depth feature** | The path tracer's per-pixel mean distance to the first hit, recorded only for temporal denoising (M20 task 5). |
| **Prop** | A player, armor stand or mob placed by hand in the scene (M17 task 4; mobs and equipment M20 task 6): `[[props]]` in the project, posed and animated through `props.<name>.<field>` tracks (`aktis_scene::Prop`). Save entities aren't props. |
| **Prop equipment** | The items a player or armor stand prop wears and holds: six item ids and leather dyes in `[props.equipment]` (`aktis_scene::PropEquipment`, M20). |
| **Gizmo** | The arrows and yaw ring painted over the viewport on the selected prop; dragging them moves or turns it (M20 task 6, `aktis-app` `gizmo.rs`). |
| **Prop layer** | An engine's own small copy of the props' geometry, kept beside the world's and rebuilt when the props change: buffers in the preview and shader packs, a box table and quad list in the path tracer (ADR 0037). |
| **Rest pose** | How Aktis draws a mob from the save (M17): standing still, legs straight, turned by its saved yaw with the head tilted by its pitch; no walking or idle animation. |
| **Weather streaks** | The rain or snow quads a shader pack draws with `gbuffers_weather` in the block columns round the camera while the scene's `[weather] rain` is above 0 (`aktis_sp::weather`, M19 task 5c, ADR 0043). |
| **Iris feature flag** | A capability a shader pack asks for in `iris.features.required/optional` (`CUSTOM_IMAGES`, `FADE_VARIABLE`, …); Aktis defines `IRIS_FEATURE_<X>` for the ones it supports and refuses a pack that requires one it lacks (M24). |
| **Vertex replay** | A shadow program's vertex stage compiled again as a compute shader and run over the pack vertex buffer before the shadow pass, so its image writes (a pack's light voxels) happen; wgpu forbids them in vertex stages (M24, ADR 0054). |
