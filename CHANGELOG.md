# Changelog

All notable changes to Aktis are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- Updated dependencies: egui and eframe 0.38, `egui_dock` 0.23, zstd 0.14, base64 0.23.
  `wgpu` and `naga` stay on 30, the version eframe 0.38 uses.

### Fixed

- The build, broken when `wgpu` and `naga` moved to 31 ahead of eframe. Dependabot no longer
  proposes major updates of these two.
- Two shader-pack GPU tests that sometimes failed because they shared a temp folder.

## [0.2.1] - 2026-12-17

App updates (M23 task 8) and viewport work: Aktis can update itself from signed releases,
the path tracer renders a quick preview and then waits for **Render**, the app stays
responsive while rendering, orthographic views get map-style controls and a compass, and
the wide projections now show in the preview. Tested by hand on macOS (Apple Silicon);
Windows is built and tested in CI but not yet smoke-tested by hand (M23). Projects from
0.2.0 still open.

### Added

- App updates: Aktis can check for new versions once a day (it asks the first time),
  download them in the background and install them when you quit, or at once with
  **Restart to update**. Edit › Updates has Check Now, Check automatically and Beta
  versions. Updates are signed, so they can come from GitHub now and from mirrors later.
  On macOS and with the portable Windows folder, the app needs write access to its own
  folder; otherwise it opens the download for you. Builds made before this change don't
  update themselves: install this release by hand once.

- Viewport: F (or the new Frame button) brings the loaded area back into view, keys 1–4
  jump to the isometric corners and 5 to a top-down map view with north up. An
  orthographic camera shows a compass.

### Changed

- Path tracer: once the camera stops, the viewport renders a quick preview (Render ›
  Preview, 16 spp by default) and stops. The new **Render** button renders the full
  samples for that view; moving the camera or changing the scene goes back to the preview.
- Path tracer: the app stays responsive while rendering. A slow pass is spread over
  several frames, and no new work is queued while the GPU is still busy, so Pause, clicks
  and camera moves take effect at once.
- Orthographic camera controls work like a map: W/A/S/D slide over the ground, scroll
  zooms towards the cursor, right-drag orbits round the middle of the view and
  middle-drag pans, so the view no longer drifts off the world.

### Fixed

- Fisheye, stereographic, 360°, panoramic and VR projections now show in the preview
  (drawn from six cube faces) instead of as plain perspective, so choosing one changes the
  viewport at once. Shader packs still show them as perspective, and the Camera tab says
  so.

## [0.2.0] - 2026-12-10

Milestones M10–M22 and M24: biomes and world look, camera and lens, sky and atmosphere,
water, materials and lighting, output and render workflow, block entities, entities and
players, selection and imports, animation II, projects II, big worlds II, and shader-pack
compatibility II and III (Photon, Sildur's Vibrant, Complementary Unbound, coloured block
light). It also brings the Chinese UI, the macOS menu bar and Finder opening of projects
from M23. Tested by hand on macOS (Apple Silicon); Windows is built and tested in CI but not
yet smoke-tested by hand (M23). Projects from 0.1.x still open.

### Added

- Shader packs: coloured block light works in BSL (`MULTICOLORED_BLOCKLIGHT`) and
  Complementary (`COLORED_LIGHTING`). Their shadow programs write the light voxels from
  the vertex stage, which now runs again as a compute pass (ADR 0054).
- Shader packs: Photon v1.4, Sildur's Vibrant v2.02 and Complementary Unbound r5.10.1
  build and render. Photon still shows dark block sides away from the sun.
- Shader packs: Iris feature flags (`iris.features.required/optional`) define
  `IRIS_FEATURE_*` for what Aktis supports; a pack that requires a missing one fails with
  an error naming it. `mc_chunkFade` and the block-emission `at_midBlock.w` are filled.

- Chinese UI: Edit › Language › 简体中文 switches the whole interface to Simplified
  Chinese at once, the macOS menu bar and shader-pack option labels (from the pack's
  `zh_cn.lang`) included. The translation is a first draft awaiting review. A bundled Noto
  Sans SC font (about 2.5 MB) draws Chinese text, so Chinese project and world names also
  show in the English UI.

- macOS: double-clicking a project in Finder opens it in Aktis, in a new tab when Aktis is
  already running.

- macOS: File, Edit and Window are in the system menu bar, with an Aktis menu (About,
  Hide, Quit) and Window › Minimize; the workspace bar no longer holds them. ⌘Z in a text
  field still undoes the typing, and Quit asks about unsaved changes and a running queue.

- Overhangs far away: far terrain within about 112 chunks of the detail area now shows
  arches, overhangs, cliff caves and the space under tree canopies in every engine,
  instead of filling them in solid. Caves that are sealed off stay filled. Reading far
  terrain takes about twice as long, and the memory estimate per far column is higher.

- Image renders up to 65 536 px a side (Video stays at 16 384). Path-traced frames too
  large for the GPU are written to PNG and EXR tile by tile, so a frame never has to fit in
  memory; JPEG stays limited to 16 384 px (larger JPEG jobs write PNG). Stop keeps the
  tiles done so far.

- Follow camera for render jobs (Deliver page, `[output] follow_camera`): each frame's
  detail area is centred on that frame's camera, so long camera paths stay in full detail.
  It also works from the command line.

- Far lights in the path tracer: lava and other glowing blocks in far terrain now glow and
  light the terrain around them, sampled like near lights.

- Hide caves (world look, on for new projects): faces that only sealed caves show are
  left out of the mesh, which cuts the quads by up to about half around spawn when far
  terrain surrounds the area. The camera's cave stays; older projects open with it off.

- Saves from before 1.13 (1.2–1.12.2) load: numeric block ids and data values become
  today's blocks through a handmade table, with fence, pane, wall, stair, chest, door and
  redstone connections worked out from their neighbours, bed, banner, skull and flower-pot
  looks from their block entities, old biomes, and old paintings, item frames, armor stands
  and mobs. Saves from before 1.2 (McRegion) show "Made before 1.2: not supported".

- Several open projects: up to 8 projects stay open as tabs in the workspace bar. New and
  Open add a tab instead of replacing the project; switching keeps each project's undo
  history, render queue and renders. Only the front project keeps its world loaded.

- Dockable panels: in the Image workspace and Video › Animate, the Project, Views (or
  Camera moves), Inspector and Renders (or Timeline) panes can be moved, stacked and
  closed. The layout is kept per mode; the new Window menu reopens panes and resets the
  layout.

- macOS: Finder shows an Aktis project folder as one file with a document icon, and the
  project dialogs pick it as a file. Double-clicking a project starts Aktis but doesn't
  open it yet.

- Unicode text on signs and text displays: characters outside the font's bitmap pages
  (Chinese, Japanese, most symbols) now draw with the game's Unicode fallback font instead
  of a hollow box.

- Pass viewer: with Passes on, Render › Show draws one light pass (sun, sky, block light or
  emission) instead of the image, through the exposure and tonemapper, without losing
  samples. Render › Pass PNGs makes renders also write each light pass as a PNG beside the
  frame (`0001_sun.png`…).

- Inspect a block: Inspector › Materials › Inspect, then a click in the viewport, shows the
  block's id, position, state, biome and the material override that applies; Edit material
  opens that override, adding one for the block if none applies.

- Diorama preset: Inspector › Camera › Diorama sets an isometric view of the whole loaded
  area, a clip box at its edges and a transparent background in one step. The
  orthographic Height now goes up to 4096 blocks.

- Copy settings: File › Copy Settings From… copies chosen groups of settings (camera, sun
  and sky, water, fog, materials, post, render, output) from another project into the open
  one. The scene groups are one undo step.

- Project templates: File › Save as Template… saves a project's settings (mode, canvas,
  frame rate, engine, lighting, materials, post, output and variants; the world when asked)
  under a name, and the New Project dialog's Start from lists templates above the recent
  projects. Picking a template sets the mode and canvas too.

- Image variants: Image projects get a Variants list of saved sun, sky and fog settings.
  Clicking one applies it, and Render variants renders the current view once per variant
  into the Renders strip, labelled "View · Variant". Saved as `[[variants]]` in the project
  file (format 2 still; older builds ignore it). ADR 0046.

- View pictures: each saved view in an Image project shows a small picture of the
  viewport, taken when the view is saved and retaken by ⋯ › Update (which also moves the
  view to the camera). Pictures are saved as `views/NNNN.png` in the project folder and
  named by the view's new `picture` field. Saving, updating, renaming and deleting views
  are now undo steps.

- Graph editor: the Timeline tab's Dope sheet / Graph switch shows keyed tracks as value
  curves (one per component for colours and vectors). Keys drag in time and value, and a
  new Bézier key mode has handles to drag (aligned; Alt moves one side). Keys store the
  handles as optional `in` and `out` fields; the project format stays 2. ADR 0044.

- More values can be animated: Samples (each frame of a job renders to the samples keyed
  at that frame, and the viewport follows the playhead), the sky colour, sky map pitch and
  roll, gradient stops, moon and stars, fog layers and material override values (emission,
  smoothness, metalness, IOR, subsurface). The dope sheet also gains the Weather, Night,
  Block light, Light groups and Render groups and a group per material override.

- Animated block textures play in Video projects: water, lava, fire, sea lanterns and
  other textures with a `.mcmeta` animation show their frame at the playhead (20 ticks per
  second, with `interpolate`), in the viewport and in renders, with every engine. Their
  LabPBR maps animate too. Image projects and stills show the first frame.

- Temporal denoising: Video projects get a Temporal checkbox under Denoise. Path-traced
  animation renders then blend each denoised frame with the previous one, following the
  camera, which calms the shimmer the denoiser leaves at low sample counts (on a test pan
  the change between frames falls to about a third). Saved as `[engine] temporal_denoise`.
  ADR 0045.

- Props II: props can be cows, mooshrooms, pigs, sheep, chickens, squid and glow squid
  (with their variants, wool colour, sheared and baby; position, yaw and head animate).
  Players and armor stands wear armour and hold items, picked from a searchable list of
  the game's items, with a dye colour for leather. A gizmo on the selected prop in the
  viewport moves it along x, y, z and turns it, snapping to 1/16 block (Shift: whole
  blocks, 15°), and keys the move when the stopwatch is on. Amends ADR 0037.

- A world opened without a custom centre loads around the animated camera instead of
  spawn, so it doesn't reload right after opening; queued jobs use the camera at their in
  point.

- Shader-pack options: Options in the Render tab's Shader pack section opens a panel with
  the pack's own screens, sliders, profiles and labels. Changes rebuild the pack half a
  second after the last edit, Reset goes back to the pack's defaults, and the row shows
  how many options are changed. Values are saved in the project per pack (by file name),
  so render-queue jobs and `aktis render` use them too. The first time a project uses a
  pack, the options set in the game (Iris's `shaderpacks/<pack>.txt`) are the starting
  values. ADR 0041.

- Shader-pack compute passes and images: packs' `.csh` programs run (`setup`, `begin`,
  `shadowcomp`, `prepare`, `deferred`, `composite`, `final`, with their `_a`…`_z`
  letters), as do `begin` and `shadowcomp` full-screen passes, `colorimgN` /
  `shadowcolorimgN` images and `image.<name>` custom images (1D, 2D, 3D, screen-relative,
  cleared or kept). BSL's coloured-light volume builds. ADR 0042.

- Shader-pack custom textures: raw files (`TEXTURE_1D/2D/3D` with a format and size, such
  as colour LUTs), resource locations (`namespace:path`, from the world's jar, mods and
  resource packs; animated textures use their first frame) and the block atlas
  (`minecraft:textures/atlas/blocks.png`) load, as do `texture.setup/begin/shadowcomp`
  lines. Programs may read them through `sampler1D`, `sampler3D` and integer samplers.

- Shader packs' `dh_shadow` program: far terrain casts shadows within the pack's shadow
  distance (unless the pack sets `dhShadow.enabled = false`). The loaded area's own blocks
  cast the shadows there.

- Shader packs draw entities and props with `gbuffers_entities`, block entities (sign
  text, banners, heads, decorated pots, end portals and gateways) with `gbuffers_block`
  and beacon beams with `gbuffers_beaconbeam`, plus their translucent versions, with
  `entityId` from the pack's `entity.properties` and `blockEntityId` from its
  `block.properties`. In the shadow pass they use `shadow_entities` and `shadow_block`,
  and `shadowEntities = false` / `shadowBlockEntities = false` leave them out, so with BSL
  and Complementary entities no longer cast shadows. Before, all of these were drawn as
  terrain.

- Shader packs draw the scene's clouds (Light → Clouds) with `gbuffers_clouds`: the same
  boxes as the path tracer and preview, shaded per face like the game's, or a flat layer
  with the pack's `clouds=fast`. Packs that set `clouds=off` (BSL, Complementary) keep
  drawing only their own clouds.

- Weather for shader packs: Light → Weather → Rain (0–1, keyable) makes it rain. Packs get
  `rainStrength` and `wetness`, a greyer sky and fog, a fading sun, moon and stars, and
  `gbuffers_weather` streaks round the camera that stop under roofs, with the resource
  pack's `rain.png`, or `snow.png` in cold biomes. Projects save it as `[weather] rain`.
  The preview and path tracer ignore it. ADR 0043.

- Shader packs draw the moon in the scene's phase (Light → Night → Phase, or the date's
  phase), from the resource pack's phase textures, instead of always the full moon.

- Chunk map: Viewport | Map in the top-right corner of the viewport shows a top-down map
  of the Project panel's save, coloured from its blocks and biomes (Surface) or one colour
  per biome (Biomes). Drag to pan, scroll to zoom from 8 points a block to 16 blocks a
  point; spawn, the save's players and the camera are marked, the area to load is
  outlined, and the block position and biome under the pointer show at the bottom left.

- Selecting on the map: Radius | Chunks on the map. With Radius a click sets the Project
  panel's centre; Chunks starts from the radius square, and a drag adds chunks, a right or
  Shift drag removes them, and a middle drag pans. Only the chosen chunks load; far
  terrain surrounds them, and the panel shows the chunk count with a Clear button and
  the memory estimate (a chunk set is never shrunk, it warns instead). Saved in project
  files as `[world] chunks` row runs.

- Structure files: File › Open Structure… (or dropping a file on the window) opens a
  vanilla `.nbt`, a Sponge `.schem` (versions 1–3) or a Litematica `.litematic` as the
  world, with the Project panel's instance. It stands on a grass floor (Floor in the
  Project panel), with its signs, banners, heads, mobs, armor stands and displays, lit from
  the sky and its lamps, and the camera frames it. Dropped on Home it starts a new Image
  project. Saved as `[world] structure`; live reload reloads the file when it changes.
  ADR 0040.

- More launchers: instances of MultiMC and PolyMC, the CurseForge app and the Modrinth App
  are listed next to vanilla and Prism ones, labelled with their launcher ("My Pack ·
  1.21.4 (CurseForge)"). PolyMC, CurseForge and Modrinth folders are found on start; Add
  folder takes any launcher's data folder, its instances folder or one instance. Old
  MultiMC jars under `versions/` are found too.

- Mod assets: an instance's mod jars (`mods/*.jar`, `.disabled` ones skipped) load between
  the client jar and the resource packs, so modded blocks draw with their own blockstates,
  models and textures, and modded biomes and block tags are known. A Mods switch in the
  Project panel turns them off (`[world] mods`); the Loaded box shows how many loaded.
  `--mod <jar>` adds one on the command line. Blocks a mod draws with its own code still
  show as unknown.

- Older worlds: saves from 1.13 to 1.17 load, with their biomes, light, signs and other
  block entities, mobs and armor stands, far terrain and chunk map. Renamed blocks (tall
  grass, paths, signs, chains, cauldrons, walls…) show with today's models, and old
  structure files get the same renames. Saves from before 1.13 aren't supported; the
  Project panel says so.

- Large chunks and pack overlays: chunks too big for their region file (saved by the
  game in a `.mcc` file of their own) now load instead of counting as failed. Resource
  packs' overlays (sub-folders a pack uses for some game versions) apply when they match
  the instance's version, so such packs show the files meant for it.

- Clip box: Inspector › Light › Clip cuts the world down to a box of whole blocks, in
  every engine and without reloading. Blocks outside it, far terrain, entities and props
  included, don't show, cast shadows or give light; cut faces stay open. On fills the
  loaded area, Fit resets to it, and Min and Max can be keyed (`clip.min`, `clip.max`).
  Saved as `[clip]` in the scene. Shader packs get the cut in their terrain, water and
  shadow programs. ADR 0039.

- Mobs: cows, mooshrooms (with their mushrooms), pigs, sheep (in their wool colour, or
  sheared), chickens, squid and glow squid from the save are drawn in their rest pose in
  every engine, with the 26.x cold and warm variants and babies.
- Armor stands from the save are drawn in their pose, with arms and base plate as saved,
  their armour (leather in its dye) and the items in their hands and on their head.
- Players from the save are drawn with their skin (wide or slim), armour and held items.
  Their skin is looked up when Skins › Download is on; otherwise they wear the default
  skin.
- World › Mobs, Armor stands and Players switch these on and off; Players starts off.
  Saved in the project's `[world]` table.
- Paintings with variants from the save's datapacks, or written inline, now show.
- Props: Inspector › Props places players and armor stands by hand. Place stands a prop on
  the block you click; position, facing and head, body, arm and leg angles can be set and
  animated (`props.<name>.<field>` tracks). Players take a skin from a PNG or downloaded by
  player name (only when you click), copied into the project's `skins/` with Classic or
  Slim guessed. Saved as `[[props]]` in the project and drawn by every engine. ADR 0037.
- Special items: chests, shulker boxes, banners (with their patterns), skulls and heads
  (player heads with their skin), decorated pots (with their sherds), conduits, shields
  (plain or with their banner pattern), tridents and copper golem statues now show in item
  frames, item displays, mob and armor stand hands and on heads, matching their blocks.
- Copper golem statues: the statue blocks show the golem in their pose (standing, sitting,
  running or star) and copper stage, facing their way.

- Sign text: signs and hanging signs show their text on both sides, in the resource pack's
  font, with colours, bold, italic, underline, strikethrough and glowing text (which lights
  the scene in the path tracer). ADR 0034.
- Banners: standing and wall banners show their colour and pattern layers from the
  resource pack, in all three engines. ADR 0035.
- Heads and skulls: skeleton, wither skeleton, zombie, creeper, piglin, dragon and player
  heads, on the floor or on walls. Player heads and custom texture heads show their skin
  when it's in the skin cache, else the default skin for their UUID. ADR 0036.
- Chests and shulker boxes: normal, trapped, ender and copper chests (single and double)
  and all shulker boxes now show in every engine, with their lids closed.
- Decorated pots, bells, lecterns, enchanting tables and conduits: pots show their sherd
  patterns, bells their bell, lecterns with a book an open book, enchanting tables their
  closed floating book and conduits their shell, in every engine.
- Beacon beams, end portals and flames: beacons on a pyramid send a beam to the build
  limit, coloured by the stained glass above, and it lights the scene in the path tracer;
  end portals and gateways show a still starfield and glow; torches, soul and copper
  torches, lit candles and candle cakes get glowing flames.
- Maps in item frames show their picture, read from the save's map files, and stay
  see-through where nothing is drawn. A map without a file still shows the map item.
- Text displays: their text is drawn with the resource pack's font, wrapped, aligned, with
  its background, opacity and shadow, on both sides; a set brightness makes it glow.
- Item components: framed items and item displays use their dye colour, custom model data,
  potion and map colours and `item_model`, so resource packs' custom models show.
- Skin downloads: Home › Minecraft › Skins › Download (off by default) fetches player-head
  skins from Mojang on the next load and keeps them in the cache folder.
- Worlds now read block entities (signs, banners, heads, decorated pots) with their blocks.
  A world with signs or banners uses 128 px texture layers so text stays sharp.

- Export formats: the Image workspace's Export menu saves a render as PNG, PNG 16-bit, JPEG
  or EXR, and Deliver adds PNG 16-bit, JPEG and EXR sequences (an EXR preset too). EXR
  holds linear light before tonemapping, with the denoised image and a `noisy` layer.
  Path-traced renders also keep `renders/NNNN.exr`, so later exports lose nothing. ADR 0030.
- Tonemappers: Post › Tonemapping › Curve picks ACES (as before), AgX, Hable, Reinhard or
  None for the path tracer and the preview's sky. Saved as `[post]`; changing it keeps the
  samples.
- Progress snapshots: Render › Snapshots saves a PNG every N samples while an Image render
  runs (`renders/0004_s0064.png`).
- Render passes: Render › Passes makes the path tracer also keep sun, sky and block light,
  emission and depth; EXR frames and renders get them as layers, with albedo and normal.
  ADR 0031.
- Light groups: with Passes on, Post › Light groups changes the strength and colour of the
  sun, sky and block light after rendering, without starting over. Each can be keyed.
- Render dumps: path-traced renders save their samples to `dumps/` every few minutes
  (Render › Dump every), on Stop and on quit. An interrupted queue job carries on from its
  dump, the Renders strip's **Continue** adds samples to a stopped render, and **Merge…**
  adds dumps rendered on other machines into one image. ADR 0032.
- Adaptive sampling: Render › Adaptive stops tracing pixels once their noise is below
  Render › Noise, so the samples go where the image is still noisy. The progress shows
  "% done".
- Tiled rendering: path-traced images too large for the GPU render in tiles instead of
  smaller, up to the canvas limit of 16 384 px. Each tile is denoised on its own; Stop,
  Continue, dumps and Merge… work tile by tile. ADR 0033.
- Command line rendering: `aktis render <project>` renders a project without a window
  (`--spp`, `--out`, `--set key=value`, `--frames`, `--queue`); `--seed-offset` and
  `--dump` render parts on several machines and `--merge` joins them. See
  `aktis render --help`.
- Faster convergence: the path view traces as many passes per frame as fit in 12 ms of GPU
  time instead of one, so images clean up several times faster on a fast GPU.
- Material overrides: the Inspector's new Materials tab gives blocks, block tags
  (`#minecraft:leaves`, read from the game and the world's datapacks) or groups (Glass,
  Leaves, Plants, Ores, Metal blocks) their own emission, smoothness, metalness, index of
  refraction, refraction and subsurface scattering, without a PBR pack. Saved in the project
  as `[[materials]]`; path tracer only. ADR 0028.
- Refractive glass: glass with a refractive override bends light like water, and joined
  glass tints light the deeper it goes. Render › Tint cap lets tinted glass pass more light.
  New projects make all glass refractive; older projects keep see-through glass.
- Subsurface scattering: leaves and plants (and any block given Subsurface) let light
  through to their shadow side. On for leaves and plants in new projects.
- Light grid: the path tracer picks nearby glowing blocks more often, so scenes with many
  lights are much less noisy at the same samples. Render › Light cell sets its size. ADR
  0029.
- Light and sun sampling: Render › Lights (None, One, Block, All) and Render › Sun (Fast,
  Importance, High). High renders caustics through water and refractive glass. Light ›
  Block light › Strength scales every glowing block and can be keyed.
- Glowing textures as lights: blocks that glow only through a LabPBR emission map now light
  their surroundings smoothly instead of only through lucky bounces.
- Water waves: Light › Water › Waves gives water moving waves (Noise, which never repeats,
  or Tiled, which repeats every 8 waves) with a keyable height and frequency. They follow the
  timeline and show in the path tracer and the preview. New projects start with Noise; older
  projects keep still water. ADR 0027.
- Water plane: Light › Water › Plane adds endless water at a chosen level that reaches the
  horizon, everywhere or only outside the loaded area and the far terrain. Path tracer and
  preview.
- Water clarity and colour: Light › Water › Clarity sets how deep water takes on its colour
  (it was fixed at 8 blocks), and Colour picks the biome colour or a custom one. Both can be
  keyed.
- Murky water: Light › Water › Murk makes water scatter light, so sunbeams show under water
  in the path tracer.
- Flowing water in the preview: sloped and side faces of water and lava use the flowing
  texture, turned to the way they flow.
- Physical sky: a new sky model with real sunsets and twilight (sunlight scattered by air,
  haze and ozone). Light › Sky › Model switches between Physical and Preetham; Haze works
  with both. New projects start with Physical, older projects keep Preetham. The preview
  shows the Physical sky behind the world too. ADR 0026.
- Seen brightness: Light › Sun and Sky get Intensity and Seen sliders. Seen changes only how
  bright the sun disc and the sky look to the camera, not the light they give; Sun › Disc
  hides the disc while it keeps lighting the scene. Both can be keyed.
- Clouds: Light › Clouds lays the resource pack's `clouds.png` over the world as game-style
  boxes. The path tracer lights them and they cast shadows; the preview shows them behind the
  world. Height and offset can be keyed, so the clouds can drift. Off in new projects.
- Moon and stars: once the sun sets, the moon (opposite it, with the resource pack's phase
  texture) lights the scene dimly and stars come out in the path tracer. Light › Night sets
  the moon's brightness, its phase (or the date's, with a sun from time) and the stars.
  Shader packs get the moon phase too.
- Fog layers: Light › Fog › Add layer puts a band of fog at a chosen height (thickness and
  density per layer, up to 4) on top of the height fog, for mist in valleys or a cloud
  deck. The path tracer and the preview show them.
- Sun from time: Light › Sun › Position › Time places the sun from a latitude, longitude,
  date and time of day. Time can be keyed, so a day can pass in an animation.
- Skybox skies: Light › Sky › Model › Skybox takes six face images (pick a folder with
  `px`…`nz` or `right`…`back` files, or each face). They light the scene like an HDRI and
  turn with the same controls.
- HDRI skies: Light › Sky › Model › HDRI lights the scene with an `.hdr`, `.exr` or `.png`
  panorama or light probe, copied into the project's `sky/` folder. Yaw (keyable), Pitch,
  Roll and Mirror turn it. Bright parts are sampled directly, so small light sources in the
  image render with little noise. The preview shows it too. Saved as `[sky.map]`.
- Colour and gradient skies: Light › Sky › Model has Colour (one colour everywhere) and
  Gradient (colours by height above the horizon, 2–8 stops edited in the panel). Both light
  the scene and show in the preview. Saved as `sky.color` and `[[sky.gradient]]`.
- Transparent background: Light › Sky › Transparent leaves the sky out of the image (it
  still lights the scene). PNGs keep the alpha, fog is partly see-through, and the denoiser
  keeps it; videos use ProRes 4444 with alpha (H.264 and H.265 have none). The viewport
  shows a checkerboard behind the image. Path tracer and preview; shader packs ignore it.

- Depth of field in the path tracer: the Camera tab's new Lens section sets the Aperture
  (lens radius in blocks; 0 keeps everything sharp, as before) and the Focus distance. Both
  can be keyed in Video projects, and saved views keep them. Saved as `camera.aperture` and
  `camera.focus_distance`; older projects open unchanged. ADR 0025.
- Lens shift: Shift X and Shift Y in the Camera tab move the frame without turning the
  camera, so tall buildings keep straight vertical lines. Works in every engine and can be
  keyed.
- Aperture shapes: the Camera tab's Shape sets how out-of-focus lights look (bokeh):
  Circle, Hexagon, Pentagon, Star, Soft, or Image, a greyscale PNG of your own that is
  copied into the project's `lens/` folder. Path tracer only.
- Orthographic camera: Projection in the Camera tab switches between Perspective and
  Orthographic, whose Height (view height in blocks) can be keyed. Isometric NE, NW, SE and
  SW buttons turn the camera into a true isometric view from that corner. Works in every
  engine; saved views keep it.
- Wide projections in the path tracer: Fisheye and Stereographic (FOV up to 360° and
  300°), 360° (a full equirectangular panorama; choosing it sets the canvas to 2:1) and
  Panoramic (360° across, FOV up and down). The preview and shader packs show a normal
  perspective view instead.
- VR stereo in the path tracer: VR left, VR right and VR both (left eye on top) render
  360° stereo panoramas for headsets. Eye gap sets the distance between the eyes (6.5 cm
  by default) and can be keyed; the canvas is set to 2:1, or 1:1 for both eyes.
- Motion blur in Video projects: the path tracer blurs camera motion over the shutter
  angle (Shutter on the Render tab, 180° by default, 0 turns it off). The viewport shows it
  at the playhead; frames where the camera stands still look exactly as before.
- Click to focus: Pick in the Camera tab, then click a block in the viewport to set the
  Focus distance (Esc cancels). It picks whole blocks, so on slabs or plants it can be up
  to a block off.

- Light motion in the UI: hover fades, the Inspector's tab underline and segmented controls
  slide to the new choice, nav-tab underlines grow from the centre, and Home ↔ workspace,
  Animate ↔ Deliver and dialogs fade in (dialogs also rise a few points). All within
  120 ms. Edit › Reduce motion turns every animation off and is remembered.
- Keyboard focus is visible on custom-drawn controls (segments, tabs, thumbnails, the
  ΑΚΤΙΣ mark, timeline buttons): a thin white outline after Tab or an arrow key. Screen
  readers now get names and states for them, and panel row labels are real labels.
- Clickable labels and thumbnails show the pointing hand. Enter creates a project in the
  New Project dialog.
- Video export needs nothing installed: release packages now ship a small LGPL ffmpeg
  (FFmpeg 9.1) next to `aktis`, built by `scripts/build-ffmpeg.sh`. It encodes H.264 and
  H.265 with the system's own encoders (VideoToolbox on macOS, Media Foundation on Windows)
  and ProRes with ffmpeg's own encoder. Aktis uses it unless you choose another ffmpeg in the
  Output section. The Quality (CRF) setting becomes a bitrate for these encoders. Each
  package carries the LGPL text and source details in `licenses/ffmpeg/`, and each GitHub
  Release attaches the exact source archive. ADR 0024.
- The Aktis logo is now the app icon on both platforms: in the macOS `Aktis.app` bundle
  (Finder, Dock, Launchpad) and the `.dmg`, on `aktis.exe` (Explorer, taskbar, Start menu
  shortcuts), on the Windows installer, and as the window icon at run time (before, the window
  showed egui's default icon). The logo also heads the README. The icons live in
  `crates/aktis-app/assets/icon/`; `scripts/make-icons.sh` regenerates them from the master
  PNG.
- Bundled fonts (SIL OFL 1.1, in `crates/aktis-app/assets/fonts/` with their licences):
  Inter for the UI, JetBrains Mono for numbers, and a Greek/Latin subset of GFS Didot for
  the banner. Release packages carry their licence texts in
  `licenses/fonts/`.
- A Claude Code project skill, `bump-version` (`.claude/skills/bump-version/`): asked to
  "update the version to X.Y.Z", an agent prepares the release (Cargo version, lockfile,
  changelog, README, roadmap, release doc), runs the checks and proposes the commit
  message. It never commits, pushes or tags.
- Biome colours (M10): grass, leaves, leaf litter and water take each biome's colour in
  every engine and in far terrain. Colours come from the client jar's biome files (and a
  save's datapacks) and the resource packs' colormaps, with the dark forest and swamp
  modifiers. Biome blend (0–7 blocks, default 2) fades the edges, as in the game. Shader
  packs get the camera's biome in `biome`, `temperature`, `rainfall` and
  `biome_precipitation`.
- Blocks without a model (modded, or newer than the jar) show as a magenta-black cube; the
  World section's Unknown switch hides them instead. The Loaded box counts them and lists
  them on hover.
- The Camera tab's To player button moves the camera to where the save's player stands and
  looks.
- The World section says "Open in Minecraft" when the game has the save open. Live reload
  (off by default) reads chunks again when the game saves them and rebuilds the world on
  screen.
- New `[world]` keys in project files: `biome_blend`, `unknown_blocks`, `watch`. Older
  files open with the defaults.

### Fixed

- The bundled ffmpeg didn't build on Windows (`scripts/build-ffmpeg.sh` asked `make` for
  `ffmpeg`, but on Windows FFmpeg's target is `ffmpeg.exe`), which failed CI's ffmpeg job
  and would have failed the Windows release packages.
- Windows: DX12 now compiles shaders with Microsoft's DXC (`dxcompiler.dll`, shipped next
  to `aktis.exe` and fetched by the build). With the old FXC the path tracer took many
  minutes to compile, which hung CI's Windows tests and would have stalled the first
  path-traced render. ADR 0055.
- Windows clippy failed on the macOS menu bar's strings, which only macOS reads.
- The path tracer's shader compiles about 8× faster on macOS (1.7 s instead of 13 s on an
  M-series Mac): fog, cloud and surface events share one copy of the sun, sky-image and
  glowing-block sampling, and every light mode one light sample. Metal had compiled the
  scene traversal 25 times; on CI's virtual GPU it gave up. Renders are unchanged.
- For contributors: `aktis-app`'s GPU tests take turns, and a test keeps the number of
  inlined copies of the path tracer's heavy functions under a budget. The frame-budget test
  no longer depends on how fast the GPU is.
- Shader packs: matrix and struct varyings, fragment inputs the vertex stage doesn't
  write, `vec3` fragment outputs, signed `%`, stage files without `#version`,
  `packHalf2x16`, 3D custom textures named like a colour buffer, and custom uniforms with
  `.0.1` matrix indexes or `CAT_*`/`PPT_*` names no longer break a pack.

- Bed items (in frames, displays and hands) drew their foot over their head; the foot is
  now one block behind, as the 26.x item definitions place it.
- Camera › To player found no player in 26.x saves, which keep player files in
  `players/data/`.
- The New Project dialog no longer changes size when switching between Image and Video.
- Unchosen segments in segmented controls (Grid / List, mode filter, engine …) gave no
  hover feedback; they now brighten.
- The Inspector's Render tab showed the Viewport section twice. It now shows it once.
- Opening the Light tab (or touching a slider whose value reads like "8.0 blocks" or
  "Waning gibbous") made the Inspector grow wider every frame, squeezing the viewport.
  Sliders now leave room for their real value box, and a row wider than the Inspector is
  clipped instead of widening it.

- CI's docs build (`cargo doc` with `-D warnings`) failed on two doc comments in `aktis-app`
  whose `<stem>` / `<name>` placeholders rustdoc read as unclosed HTML tags. They are now
  in code spans.
- Add folder on a single Prism instance looked for the client jar two folders up, which
  missed it when the instances folder had been moved (`InstanceDir`). It now finds the
  instance's real data folder.

### Changed

- Shader packs: `MC_OS_MAC` is no longer defined on macOS; packs used it to work around
  Apple's OpenGL, and Complementary turned coloured light off with it.

- Re-centring keeps the overlap: when the camera leaves the middle of the detail area,
  only the chunks entering it are read and swapped into every engine, and the rest stays
  as it is. Far terrain reads only the chunks it lacks or needs finer. A re-centre takes
  about a third less time in the background, and the path tracer and shader packs no
  longer rebuild their whole world afterwards.

- Chunk streaming: the detail area now slides with the camera a chunk at a time, so it
  stays centred on the camera as you fly. New block textures the chunks bring are added
  to the engines' textures in place instead of rebuilding the world.

- Live reload updates only what the game saved: changed chunks and the ring round them
  are re-meshed and swapped into every engine in place, so the rest of the world stays
  and nothing reloads. It also watches the far terrain's chunks and refreshes them. When
  a change brings new block types or changed block entities, or touches more than a
  quarter of the chunks, the world is rebuilt as before.

- Switching engines no longer re-meshes the world: the mesh is kept, so the Path Tracer
  and shader packs build their geometry from it (about half the time on big worlds). The
  memory budget counts the kept mesh, so the estimate for the Path Tracer and shader packs
  is a little higher.

- All UI text now comes from one table (`crates/aktis-app/src/strings/`), ready for
  translations; English is the only language so far. A test fails on UI text written
  elsewhere.

- Merge… now runs in the background: the Renders strip shows a spinner while it works and
  the app stays responsive. Adaptive sampling counts finished pixels without pausing the
  viewport; the count may lag a pass or two.

- New Project › Start from (a template or a project) now also takes the variants and
  output settings, and copies the sky images the scene names into the new project.

- `--world` also takes a structure file (`.nbt`, `.schem`, `.litematic`).
- For contributors: the block light-level table moved from `aktis-render` to `aktis-world`
  (`aktis_world::light_level`; `aktis_render::mesh::light_level` still works).
- The preview draws stained glass, water and other see-through blocks back to front, so
  overlapping ones blend in the right order from any side.
- Apply now sits below the Resource packs section, so it stays visible when the section is
  closed. It also applies Biome blend and Unknown.
- Far terrain keeps a biome per column (10 bytes per column instead of 8), and the path
  tracer's far field 12 bytes per column instead of 8.
- M24 (shader-pack compatibility III) is done (2026-12-10). Its leftovers moved to M23
  (the Windows smoke test) and to the new M25 (Photon's side lighting and coloured
  lights, storage buffers, vertex-stage atomics and entity voxels). Smoke-test rows
  140–141 cover it.
- M22 (big worlds II) is done (2026-12-10). Its leftover moved to M23 (the Windows smoke
  test). Smoke-test row 136 covers it.
- M21 (projects II) is done (2026-12-07). Its leftovers moved to M23 (the Windows smoke
  test, Finder opening a double-clicked project, the Chinese UI). Smoke-test rows 124–135
  cover it.
- M20 (animation II) is done (2026-12-06). Its leftover moved to M23 (the Windows smoke
  test). Smoke-test rows 121–123 cover it.
- M19 (shader-pack compatibility II) is done (2026-12-06). Its leftovers moved to M23 (the
  Windows smoke test) and the new M24 (Photon, Sildur's Vibrant and Complementary Unbound,
  Iris feature flags, image writes from vertex stages). Smoke-test rows 119–120 cover it.
- M18 (selection & imports) is done (2026-12-06). Its leftovers moved to M23 (the Windows
  smoke test) and M22 (pre-1.13 saves). Smoke-test rows 111–118 cover it.
- M17 (entities & players) is done (2026-12-05). Its leftovers moved to M23 (the Windows
  smoke test), M20 (armour and held items on props, mobs as props, a move gizmo) and M19
  (shader packs' `gbuffers_entities`). Smoke-test rows 105–110 cover it.
- M16 (block entities) is done (2026-12-04). Its leftovers moved to M23 (the Windows
  smoke test), M17 (special item renderers, copper golem statues, datapack painting
  variants), M19 (shader packs' `gbuffers_block`) and M21 (the Unicode font fallback).
  Smoke-test rows 99–104 cover it.
- M15 (output & render workflow) is done (2026-12-04). Its leftovers moved to M23 (the
  Windows smoke test), M21 (a pass viewer and pass PNGs; Merge… and the adaptive count off
  the UI thread) and M22 (images past 16 384 px). Smoke-test rows 92–98 cover it.
- M14 (materials & lighting) is done (2026-12-04). Its leftovers moved to M23 (the Windows
  smoke test), M20 (keying material override values) and M22 (lights in far terrain).
  Smoke-test rows 86–91 cover it.
- M13 (water) is done (2026-12-03). Its leftovers moved to M23 (the Windows smoke test) and
  M20 (flowing water and lava textures that animate). Smoke-test rows 80–85 cover it.
- M12 (sky & atmosphere) is done (2026-12-03). Its leftovers moved to M23 (the Windows
  smoke test) and M19 (the shader packs' moon showing its phase). Smoke-test rows 70–79
  cover it.
- M11 (camera & lens) is done (2026-12-03), with nothing left over but the Windows smoke
  test (M23). Smoke-test rows 62–69 cover it.
- M10 (biomes & world look) is done (2026-12-03). Its leftovers moved to M22
  (live reload of changed sections only) and M18 (biomes of 1.13–1.17 chunks). Smoke-test
  rows 57–61 cover it.
- The roadmap now plans milestones M10–M23. Each one lists its tasks, how to check them, and
  the questions to settle first, with defaults. They cover everything that was planned after
  0.1.0, plus features studied in Chunky (biome colours, depth of field and other projections,
  Nishita and HDRI skies, water waves, material overrides, render dumps, block entities,
  players and more). The Chunky items are to be re-implemented, never copied, because Chunky
  is GPL-3.0.

- The denoiser is built in by default: `denoise` is now a default feature, and the first
  `cargo build` downloads the pinned Open Image Denoise 2.5.1 package (checked against
  Intel's SHA-256) into `.oidn/`. `cargo run` and `cargo test` find it without `OIDN_DIR`,
  `--features` or `PATH` changes. `--no-default-features` builds without it. CI checks both
  ways, and a new CI job encodes every video preset with the bundled ffmpeg. ADR 0024.

- Video formats the ffmpeg in use has no encoder for are greyed out ("Not in this ffmpeg"),
  and the encoder is chosen from what that ffmpeg has: x264/x265 if present, else the
  system's.

- New look, "Graphite" (ADR 0023): a dark, flat, square theme with one accent (off-white
  ink on near-black), thin rules instead of boxes, and a fixed type scale. There is no light
  theme any more.
- Home shows the Greek banner "ΑΚΤΙΣ" in GFS Didot capitals, with tabs below it instead of a
  side menu. Project cards fill the row width; Grid/List and sort sit beside the search.
- The workspace has one 38 pt bar: the ΑΚΤΙΣ mark (back to Home), menus, project name,
  canvas and fps, then Render and the engine switch on the right.
- Panels use label/value rows, segmented controls for small choices and primary buttons
  for the main action. All UI text is shorter: no explanatory lines, short tooltips, short
  notes and dialogs.
- The documented local checks (`CLAUDE.md`, `CONTRIBUTING.md`, `docs/dev/`, the PR
  template) now include CI's `cargo doc` step, and `CLAUDE.md` §7 says to put `<…>`
  placeholders and generics in doc comments inside backticks.

## [0.1.1] - 2026-12-02

Projects and workspaces (M9): Aktis opens on a Home screen of recent projects, and each
project is an Image or a Video project with its own workspace. Tested by hand on macOS
(Apple Silicon); Windows is built and tested in CI but not yet smoke-tested by hand.
Projects from 0.1.0 still open; saving one writes a project folder beside it.

### Added

- Autosave: while a project has unsaved changes, it is saved every 30 s to
  `.autosave.toml` in its folder. If the app quits without saving (a crash, say), opening
  the project offers to recover the changes. Quitting with unsaved changes now asks Save /
  Don't Save / Cancel. The last project reopens from its file at start-up.

- Image projects have their own workspace. **Render Image** renders the canvas in the
  background (Stop keeps what the path tracer has so far; Cancel discards it). Finished
  renders go to a **Renders** strip at the bottom: click one to view it, right-click to
  compare two with a split slider, pin, or move it to the Trash. Export… saves one
  anywhere. The last 20 are kept (pinned ones too) in the project's `renders/` folder.
  **Views** save camera positions to come back to.

- Video projects have two pages in the header. **Animate** has a transport bar under the
  viewport (to in/out, previous/next key, play, loop, frame) and "Camera moves" with
  Orbit…. **Deliver** has output presets (Web, Small, Archive, Edit, Frames), a destination
  in the project's `exports/` folder by default, and the project's render queue.
  Render opens Deliver.
- An Inspector replaces the right panel: Camera, Light, Render and Post tabs. In video
  projects a ◆ beside each animatable value adds or removes a key at the playhead. The
  engine choice moved to the header; Exposure moved to Post.
- Each project keeps its own render queue in `queue.toml` in its folder. The single queue
  from 0.1.0 goes to the project that was open.

- Workspace header: Home, the project's name, an IMAGE/VIDEO badge and a canvas chip.
  Click the chip to change the canvas: the mode's presets, a custom size with aspect lock
  and swap. Each change can be undone, and the vertical field of view stays the same.
- Viewport section: Preview scale (25 / 50 / 100 % of the canvas, for a faster viewport)
  and composition guides (rule of thirds, golden ratio, centre cross), plus safe areas for
  videos.

- Projects are now saved as project folders, `<Name>.aktis/`, holding
  `project.aktis.toml` and a `thumbnail.png` of the view. File › Open… picks a project
  folder; File › Open Project File… opens a `.toml` file. This is the first step towards a
  Home screen and separate Image and Video workspaces (M9).
- Each project has a mode, Image or Video, and a canvas size (`[canvas]`) in its file
  (project format 2). Projects saved so far are Video projects.
- A Home screen is now the start screen. It shows recent projects as a grid or list with
  thumbnails, mode, canvas size, world and date, and has search, an Image/Video filter and
  sort. Each project has Open, Reveal, Duplicate, Rename, Remove from Recents and Move to
  Trash (Recycle Bin on Windows). Missing projects can be located again. Drop a project on
  the window to open it. New Image and New Video open a New Project dialog: canvas presets per mode, custom
  size with aspect lock and swap, frame rate and duration for videos, name and location, an
  optional world, and "Start from" another project's world, packs, engine and lighting.
  File › New… opens it too. The last
  project waits as a Continue card. A Minecraft page lists your installs and lets you add
  or remove folders and forget added packs. `--world` on the command line still opens
  straight into the workspace.

### Changed

- The Output section's resolution became the canvas, set from the header. Render size is
  replaced by Preview scale; rendering at the viewport's own pixel size is gone. Save PNG
  saves the canvas at the Preview scale. The Output section (format, quality, ffmpeg) now
  shows only in Video projects.

- Saving a project from 0.1.0 (a single `name.aktis.toml` file) writes a `name.aktis/`
  folder beside it; the old file is left unchanged. Old files with keys open as Video
  projects. Those without keys open as Image projects, which don't save timeline edits
  or Output format settings until the Image workspace arrives; a note says so when one opens.
- Saved app state: added install folders and resource and shader pack lists are kept as a
  library shared by all projects. Your existing lists carry over.

- Releases: macOS downloads are now a `.dmg` with an `Aktis.app` to drag into
  Applications (Apple Silicon and Intel), instead of a `.tar.gz`. Windows gets an
  installer, `aktis-<version>-windows-x64-setup.exe`, that installs per user, with no
  administrator prompt, and adds a Start menu shortcut and an uninstaller. The
  portable `.zip` stays. Packages are still not signed with a developer certificate.

### Fixed

- Symbols in the resource-pack and shader-pack lists (move up/down, forget, warning) and
  the render queue's reorder buttons showed as empty boxes: egui 0.37's default fonts
  have no emoji fonts, so they're now enabled.

- Path Tracer: the trace shader failed to compile on Windows (DX12/FXC: "array
  reference cannot be used as an l-value"), so path-traced renders and jobs failed there.
- Docs: `cargo doc` failed on a link to a private item in `aktis-sp`.
- Tests: GPU tests skip software adapters (WARP on Windows CI), where the job-runner
  tests ran for minutes and then crashed the test process. A new compile-only test,
  `shaders_compile_on_any_adapter`, still builds the path tracer and preview pipelines
  there, so FXC shader errors are still caught.
- Tests: tests in `preview_gpu.rs`, `pack_geometry.rs` and `shadow_gpu.rs` no longer
  share a temp pack folder (one test's cleanup could delete another's files: "Invalid
  argument" on macOS CI, a short mesh on Windows CI).

## [0.1.0] - 2026-12-01

First release, a **beta**: every planned milestone (M1–M8) is done. Tested by hand on macOS
(Apple Silicon); Windows is built and tested in CI but not yet smoke-tested by hand.

### Highlights

- **Worlds:** opens Java Edition 26.3 saves from the vanilla launcher or Prism Launcher,
  with the instance's resource packs stacked on top of your own client jar (no Mojang
  assets are shipped).
- **Preview:** a rasterized fly-through of the selected area, with water, lava, paintings,
  item frames and display entities.
- **Path Tracer:** progressive GPU path tracing with a Preetham sky and sun, LabPBR
  normal and specular maps, glowing blocks as lights, refracting water, height fog with
  light shafts, and Open Image Denoise.
- **Shader Pack:** OptiFine/Iris packs run outside the game, compiled for Metal and
  DX12/Vulkan, shadows and custom textures included. BSL and Complementary Reimagined
  render.
- **Animation:** a keyframe timeline for the camera, sun, sky and fog, real-time
  playback with the camera path drawn, project files (`*.aktis.toml`), a render queue,
  PNG sequences and MP4/MOV video through your own ffmpeg.
- **Big worlds:** a memory budget that lowers the detail radius to fit, one geometry
  copy per engine in use, far terrain out to 512 chunks in every engine (through
  Distant Horizons programs in shader packs), and a detail area that follows the camera.

### Known limitations

- Windows: not smoke-tested by hand. Binaries aren't signed or notarized (on macOS,
  right-click → Open the first time).
- Fixed plains biome tint; no block entities (chests, signs, …) or mobs.
- Shader packs: pack defaults only (no options UI); no compute passes, raw custom textures,
  clouds/weather/particle/entity programs; far terrain casts no shadow (`dh_shadow` isn't
  run).
- Far terrain is a heightfield: no overhangs, caves, entities or biome tints far away.
- No headless rendering, 16-bit PNG/EXR, motion blur or animated block textures.

### Added
- Re-centring: when the camera flies more than half the detail radius from the centre, a new
  detail area (and its far terrain) loads around it in the background and replaces the old
  one, keeping the view (about half a second at detail 8 / far 128 on the test save). Not
  during playback or render jobs, or when the Project panel's Centre is custom. The Loaded
  box shows the current centre.
- Far terrain in shader packs: packs with Distant Horizons programs (BSL, Complementary)
  draw the far terrain with `dh_terrain`/`dh_water`, compiled with `DISTANT_HORIZONS` and
  given the `dh*` uniforms, `dhMaterialId` and DH depth textures, so their fog, water and
  composites treat it as they do with the Distant Horizons mod. Packs without those programs
  show no far terrain, and the Render panel says so. Far terrain casts no shadow in shader
  packs yet.
- Far terrain in the path tracer: the far columns are traced as a heightfield after the
  detail area, so they show in the path view (with the sun's shadows, sky light and
  bounces, and water that reflects and absorbs) and the albedo view (matching the preview).
  Radius 128 on the test save adds 6.8 MiB on the GPU; the path view takes about twice as
  long per sample when far terrain fills the view.
- Far terrain in the preview: beyond the detail radius, out to the new **Far radius**
  (Project panel, default 64 chunks, up to 512; `--far-radius`; `far_radius` in project
  files, missing = none), the terrain is drawn as coloured block columns that get coarser
  with distance, with water over the sea floor. It meets the detail area without a gap and
  counts towards the memory estimate (radius 128 on the test save: 0.15 s to read, 43 MiB
  on the GPU).
- Far-terrain colours (not drawn yet): `aktis_render::lod::LodPalette` gives every block
  state one colour, the mean of its top texture (tinted), with water, waterlogged plants
  and snowy blocks handled.
- Far-terrain data (not drawn yet): `aktis_world::lod` reads one column (top block and,
  under water, the ground) per 1–16 blocks square from the chunks' saved heightmaps, in
  rings that get coarser with distance. The whole 26.3 test save reads in 0.13 s into
  4.8 MiB; columns match the full block data exactly.
- Memory budget (Project panel, Auto = half of your RAM, or a number of GB; also
  `memory_budget_gb` in project files and `--memory-budget`): before loading, Aktis counts
  the chunks the save really has around the centre and estimates the load's peak memory for
  the engine in use. If it's over the budget, a smaller radius loads and the app says so
  ("Radius lowered from 64 to 21 to fit the 4.0 GB memory budget."); the panel shows the
  estimate and warns before Load. Queued jobs follow it too. Running out of GPU memory
  while uploading a world now disables that engine with a message instead of crashing.
- Opt-in benchmark `m8_big_world`: time and memory of each load stage (chunks, assets,
  mesh, quad grid, preview, path-tracer and shader-pack uploads) and of freeing them, with
  the macOS process footprint split into malloc and GPU; byte counts
  `BlockGrid::heap_bytes`, `WorldMesh::heap_bytes`, `PackMesh::heap_bytes` and
  `ShaderPackRenderer::world_gpu_bytes`. Results in `docs/subsystems/far-terrain.md` →
  "Measurements".
- Big worlds (M8) design: `docs/subsystems/far-terrain.md` (detail area plus a far-terrain
  heightfield in LOD rings for every engine, a memory budget, one geometry copy per engine
  in use, re-centring), ADRs 0019 and 0020, the planned `far_radius` and
  `memory_budget_gb` project-file fields in `scene.md`, baseline load times and memory on
  the 26.3 test save, and the M8 task list in the roadmap. No code yet.
- Animation performance notes: frame times per engine at 1080p, encode times and the
  shader-pack warm-up check (`docs/subsystems/animation.md` → "Performance"), from a new
  opt-in benchmark.
- Video: animation jobs can write MP4 (H.264 or H.265) or MOV (ProRes 422 HQ) through your
  own ffmpeg, found on PATH or in the usual install folders (or chosen in the Output
  section). Frames render first, then ffmpeg encodes them with BT.709 colour; the frames
  are deleted unless Keep frames is on. A failed encode shows ffmpeg's message and offers
  Encode again.
- Render queue: "Add animation…" and "Add still…" in the Render queue tab queue a snapshot
  of the project; Start renders the jobs one after another at the output resolution to
  numbered PNG files, loading each job's world and shader pack as needed, with
  Pause/Resume, Cancel, progress, time left and a log line per frame. Jobs can be
  reordered, duplicated, run again, removed or opened as a project. The queue is saved
  with the app; an interrupted job resumes, skipping frames already on disk, and quitting
  while it runs asks first. The viewport shows the frame being rendered meanwhile.
- Output resolution: an Output section with presets (720p to 4K) or a custom size. With
  Render size "Output" (the default) the viewport renders at that resolution, fitted
  inside a frame guide, and Save PNG saves that size; "Viewport" keeps the old behaviour.
  Custom and hand-edited sizes are rounded to even numbers.
- Orbit helper: "Orbit…" in the timeline header writes camera keys around a circle (centre,
  radius, height, start angle, turns either way, start and duration; starting where the
  camera is) plus a Look at key on the centre, replacing keys in that range. One undo step.
- Timeline playback: Play/Pause (header button or K) and Loop play the in/out range in
  real time, dropping frames rather than slowing down. The path tracer shows the preview
  while playing; shader packs follow the playhead's time even when stopped. The preview
  draws the camera path with its keys while the Timeline tab is open, and the viewport
  darkens what lies outside the output's aspect (frame guide).
- Undo and redo: an Edit menu with Undo (Cmd/Ctrl-Z) and Redo (Shift-Cmd/Ctrl-Z) for scene
  and timeline edits, up to 100 steps. A drag or slider pull is one step; flying the camera
  isn't recorded. New and Open clear the history.
- Timeline key editing: click, Shift-click and box selection; drag keys (snapped to
  frames, Alt for free); Delete; Cmd/Ctrl-C and -V to copy and paste keys at the playhead
  (also between projects); right-click to change a key's mode or turn on Constant speed.
- Timeline panel: a bottom panel with Timeline and Render queue tabs. The dope sheet lists
  Camera, Sun, Sky and Fog values with a stopwatch, value fields and ◀ ◆ ▶ each, a time
  ruler with the playhead, and key diamonds shaped by mode. With a stopwatch on, changes
  set a key at the playhead; the fly camera never does and offers "Key camera" instead.
- Frame clock for animation (`FrameInput::clock`): each path-traced animation frame gets
  its own noise (still images are unchanged), and shader packs get `frameTimeCounter`,
  `frameTime` and real previous-frame matrices on consecutive frames, so their waves,
  clouds, TAA and motion blur can follow the timeline. The viewport passes the playhead's
  clock.
- Project files: a File menu with New, Open…, Save and Save As… (Cmd/Ctrl-N, -O, -S,
  Shift-Cmd/Ctrl-S) reads and writes `*.aktis.toml` (world, packs, engine, scene,
  timeline, output). The title shows the file and `•` for unsaved changes; New and Open
  ask before discarding them. A project whose world is missing opens with notes and keeps
  its timeline.
- Keyframe timeline model (`aktis_scene::timeline`): one track per animatable scene value,
  key modes step/linear/smooth/ease, angles taking the shorter way round, a centripetal
  Catmull-Rom camera path with optional constant speed, Look at, and `[timeline]` TOML.
  Not in the app yet.
- Camera roll: `[camera] roll` in degrees (default 0; positive turns the camera clockwise),
  a Roll slider in the Camera panel, applied by the preview, the path tracer and shader
  packs. Old scene files load level.
- Animation (M7) design: `docs/subsystems/animation.md` (per-property keyframe tracks,
  camera paths, timeline panel, playback, output, ffmpeg video, render queue), ADR 0018,
  the planned `*.aktis.toml` project-file format in `scene.md`, and the M7 task list in the
  roadmap. No code yet.
- Shader-pack shadow pass: packs with a `shadow` program draw the world into a shadow map
  (`shadowtex0`/`shadowtex1`, `shadowcolor0–7` with their formats and clears,
  `shadowMapResolution`, `shadowDistance`, `shadowIntervalSize`) before the frame, so BSL
  and Complementary render shadows.
- Shader-pack shadow filtering: with `shadowHardwareFiltering` on, shadow compares
  (`shadow2D`, `texture` on a `sampler2DShadow`) blend four compares as GL's linear filter
  does, so shadow edges are soft. Set per pack through a pipeline constant (ADR 0017).
  `shadowtexNearest` turns it off. `shadowcolor` is sampled linear unless
  `shadowcolorNNearest` is set.
- Shader-pack custom textures: `texture.<stage>.<sampler>`, `customTexture.<name>` and
  `texture.noise` PNGs, sampled with the filtering their `.mcmeta` gives. Complementary's
  clouds take their real shape. Raw and resource-location textures are logged as
  unsupported.
- Shader-pack per-buffer blends: `blend.<program>.<buffer>`.
- Cargo workspace with crates `aktis-assets`, `aktis-world`, `aktis-scene`, `aktis-render`,
  `aktis-pt`, `aktis-sp` and `aktis-app`.
- `RenderEngine` trait with stub Path Tracer and Shader Pack engines.
- Scene data (camera, sun, sky, fog) with a TOML format.
- Resource location parsing and resource-pack priority stack.
- Minecraft install discovery for the vanilla launcher and Prism Launcher: lists instances,
  their version, client jar, saves and resource packs (`aktis_assets::install`).
- Reading asset files from the client jar and resource packs (zip or folder), highest-priority
  source first, with listing and `pack.mcmeta` descriptions (`AssetStack::read`, `list`).
- Blockstate parsing (`variants` and `multipart`, including `OR`/`AND`/negated conditions) and
  model selection with deterministic per-position weighted picks (`BlockStateDef`).
- Block model resolution and baking: parent chains, texture variables, elements with face,
  element and blockstate rotations, `uvlock`, tints, cullfaces and the 26.x model additions
  (texture objects, free/multi-axis element rotation, `shade_direction_override`,
  `light_emission`) (`ModelBaker`).
- Block texture array: loads referenced textures (first animation frame), scales them to one
  layer size, builds linear-light mips and classifies alpha as opaque/cutout/translucent
  (`TextureArray`).
- World loading for 26.3 saves: `level.dat` (name, version, spawn), 26.x dimension folders,
  region files and section palettes (26.x and older forms) into a sparse block grid for a
  selection; only fully generated chunks are loaded (`World::load`).
- CPU meshing: per-section opaque/cutout/translucent vertex data from a block grid,
  with neighbour face culling, fixed plains tints, shading normals and emitted light
  (`aktis_render::mesh`).
- `BlockStateDef::select` and `Selected` for position-independent weighted model lists;
  `BlockGrid::set`.
- Rasterized preview engine (`PreviewRenderer`): uploads a meshed world and its texture array
  and renders it with per-face shading, sun diffuse, alpha-tested and blended passes, reverse-Z
  depth and a sky colour into an offscreen texture (ADR 0006).
- `RenderEngine::output()` and `EngineOutput`; `RenderError::DeviceLimit` / `Gpu`; RGBA8
  texture readback (`aktis_render::readback`).
- `Camera::forward()`, `Camera::right()` and `Sun::direction()` with documented conventions.
- Progressive engines: `RenderEngine::reset()` and `progress()` (`Progress`). The viewport
  keeps adding sample passes while a progressive engine is selected and shows the preview
  while the camera moves.
- Path-tracer acceleration structure (`aktis_pt::accel::QuadGrid`): the preview's quads sorted
  into an 8³-brick grid, with a CPU reference ray traversal (front/both faces, alpha-test
  callback, preview-matching ties for coplanar faces) (ADR 0007).
- Path Tracer engine on the GPU (`aktis_pt::PathTracer`): uploads the quad grid and block
  textures and traces it in a compute shader. Its albedo view matches the preview pixel for
  pixel on test blocks; select "Path Tracer" in the Render panel (the preview is shown while
  the camera moves). The engine choice is saved.
- Path-traced view (the Path Tracer's default): sunlight with shadow rays, a constant sky,
  diffuse bounces with Russian roulette, anti-aliasing; samples accumulate over frames
  (progress in the viewport) and are tonemapped with exposure and an ACES curve (ADR 0008).
  The albedo view remains as a debug view; View and Exposure controls in the Render panel.
- Preetham daylight sky for the path tracer: sky colour and brightness from the sun's
  position and haze, sunlight dimmed and reddened by the atmosphere, a visible sun disk and
  soft shadows from its size; fades to black after sunset.
- The path tracer splits each pass into bands of rows (at most ~524 k pixels each, one GPU
  submission per band), so large images don't trip the Windows GPU watchdog.
- Opt-in path-tracer benchmark on a generated world (`AKTIS_BENCH=1`, no game assets needed)
  and path-view timing in the real-world test.
- Path-tracer controls in the Render panel: samples target, bounces, a progress bar with
  render time and ms per sample, Pause/Resume, Restart and "Continue ×2"; view, samples and
  bounces are remembered between runs.
- PNG export: "Save PNG…" in the Render panel saves the selected engine's current image at
  the viewport's size (`aktis_render::export`); `EngineOutput` now carries its texture.
- Path-tracer materials: cutout textures (leaves, flowers) let light through their holes for
  shadows and bounces; translucent blocks (glass, water) are partly see-through and tint the
  light and shadows behind them; emissive surfaces (lava) glow and light their surroundings.
- `camera.exposure` (EV), `sun.angular_diameter` and `sky.turbidity` in the scene format;
  Size and Haze sliders in the Sun panel.
- Shared block texture upload (`aktis_render::textures`).
- Shared camera math (`aktis_render::camera::CameraRig`): view/projection matrices and primary
  rays from the same camera, used by every engine.
- egui application shell (`aktis`).
- Viewer: `aktis --jar <client.jar> --world <save> [--radius N] [--center x,z]` loads the
  area around spawn on a background thread and shows it in the preview viewport; fly camera
  (WASD, Space/Shift, Ctrl to sprint, right-drag to look, scroll for speed), frame-rate
  readout and world stats. The app requests the adapter's full wgpu limits so large block
  texture arrays fit.
- Project panel: choose a Minecraft instance (auto-discovered or an added folder via a native
  dialog) and a world, set the selection centre, chunk radius and Y range, then load in the
  background with progress and Cancel. Choices, camera, sun and fly speed are saved, and the
  last world reopens on start.
- Simple water and lava in the preview: fluid blocks, waterlogged blocks and seagrass/kelp get
  a box with a level-based surface height; water is translucent and tinted, lava is opaque and
  glows.
- Resource packs on top of the client jar: `AssetStack::open(jar, packs)` and
  `aktis --pack <path>` (repeatable, later packs win). Packs that can't be opened are left
  out; packs made for another game version are used with a warning (pack formats from
  `pack.mcmeta` vs. the jar's `version.json`). The "Loaded" box lists the packs and warnings.
- Resource Packs section in the project panel: enable packs from the instance's
  `resourcepacks/` or add any zip/folder, order them (top wins), see each pack's description
  and a warning for missing or other-version packs, and Apply them to the world on screen
  (keeps the camera and reuses the loaded blocks instead of reading chunks again). Choices
  are saved per instance.
- "Max texture size" in the Resource Packs section (16–512 px, default 128): high-resolution
  pack textures are scaled down to it to bound GPU memory, with a memory estimate; the
  "Loaded" box shows the texture array's size and memory (ADR 0009).
- LabPBR maps: `<texture>_n.png` (normal, AO, height) and `<texture>_s.png` (smoothness,
  F0/metals, porosity/SSS, emission) from resource packs are loaded into arrays aligned with
  the block textures, with defaults for textures without maps and decoders following LabPBR
  1.3 (`aktis_assets::decode_normal`, `decode_specular`). The "Loaded" box counts the maps.
  The path tracer binds them, and two debug views ("Normal map", "Specular map") show the
  stored texels of the surface under each pixel.
- Normal mapping in the path tracer: LabPBR normal maps tilt how surfaces catch sunlight and
  scatter bounced light (`aktis_pt::shading` holds the tangent-frame math, mirrored in the
  shader). Worlds without maps render exactly as before.
- Specular materials in the path tracer from LabPBR specular maps: smoothness, dielectric
  reflectance, the eight LabPBR metals (exact conductor Fresnel) and albedo-coloured metals,
  with sharp sun reflections on smooth surfaces (GGX, Smith, Fresnel, multiple importance
  sampling; `aktis_pt::brdf`, ADR 0010).
- Emission maps in the path tracer: the LabPBR specular map's alpha makes texels glow; a
  block glows with the brighter of its light level and its map (`aktis_pt::color::emission`).
- "PBR materials" checkbox in the path tracer's settings: switches the LabPBR maps on and off
  without reloading (off renders like a world without maps); saved with the other settings
  and disabled when the loaded packs have no maps (`PathTracerSettings::pbr`).
- Milestone M3 (PBR & packs) is complete: tested with a real LabPBR pack and smoke-tested on
  macOS.
- Denoiser features in the path tracer: every path pass also accumulates the first surface's
  albedo (a metal's reflectance, tinted by glass in front) and shading normal, the inputs
  Intel Open Image Denoise will take (`PathTracer::read_features`, `aktis_pt::Features`).
  Two new views, "Albedo AOV" and "Normal AOV", show them.
- `aktis_render::readback::read_buffer` copies a GPU buffer to the CPU.
- Optional `denoise` Cargo feature that links Intel Open Image Denoise 2.5.1
  (`aktis_pt::denoise`; the app logs whether the denoiser works at start-up), with
  `scripts/fetch-oidn.sh` to download the pinned official package and
  `scripts/bundle-oidn.sh` to ship it. Release archives are built with the feature and carry
  the OIDN libraries and licences (ADR 0011). CI also builds and tests with the feature; the
  release workflow can be run by hand as a dry run that publishes nothing.
- Denoising in the path tracer (with the `denoise` feature): the path view's colour and
  features are read back (`PathTracer::denoise_input`), denoised by OIDN on the CPU on the
  calling thread or a worker thread (`aktis_pt::denoise::{denoise, Denoiser}`), and shown
  tonemapped (`PathTracer::show_denoised`, `show_raw`). Results for an image that has moved
  on are ignored. A 1280×720 image takes about 150 ms.
- Blocks that glow by their block state now glow in the path tracer and look bright in the
  preview: glowstone, sea lanterns, torches, lanterns, froglights, lit furnaces, redstone
  lamps and torches, campfires, candles (by count), sea pickles under water, respawn anchors
  and more (`aktis_render::mesh::light_level`, Aktis's own table of the documented levels).
- Glowing blocks are sampled as lights in the path tracer: each surface sends a shadow ray to
  a point on a glowing quad picked by its power, combined with bounce hits by multiple
  importance sampling (ADR 0012). Lamps, torches and lava light their surroundings with far
  less noise (12× lower error in a test at 16 spp); scenes with glowing blocks take about a
  third longer per sample.
- Water and lava surfaces slope: each top corner's height comes from the fluid around it, so
  flowing water runs down from its source in a continuous surface, dips at drops and rises
  to meet water above (both engines). The path tracer traces such non-flat faces as two
  triangles, split exactly as the preview draws them (ADR 0007 addendum).
- Real water in the path tracer: water surfaces reflect and refract (index 1.33, Fresnel),
  water absorbs light with depth so shallows are clear and deep water turns blue, the
  camera can be under water, and sunlight and lamps reach under water through the surface
  (ADR 0013). Water's vanilla texture is no longer used by the path tracer.
- Entity reading: `World::load_entities` reads paintings, item frames, glow item frames and
  block/item display entities (position, rotation, variant, facing, item, block state,
  transformation, billboard) from the world's entity region files, including riders, in both
  the 26.x and older NBT spellings.
- Item models: item definitions (`items/<id>.json`: model, composite, condition, select,
  range dispatch) with layer tints, model `display` transforms, and `builtin/generated`
  sprites extruded into 1/16-thick 3D models (`ItemDefinition`, `ModelBaker::bake_item`).
  Special renderers (chests, banners, heads, shields, shulker boxes…) are reported, not
  drawn.
- Paintings, item frames and glow item frames (with their item), block displays and item
  displays are drawn in the preview and the path tracer. Glowing blocks shown by block
  displays light their surroundings. Maps in frames show the map item, not the map picture;
  billboarded displays don't turn to the camera.
- Height fog: new scene fields `fog.height_falloff`, `base_height`, `color` and `anisotropy`
  next to `density`, and a Fog panel. The path tracer scatters light in the fog (haze, light
  shafts, fog shadows, glow around the sun and lamps); the preview fades to the fog colour.
  Old scene files load without fog.
- Denoise controls in the Render panel (builds with the `denoise` feature): Denoise on/off,
  denoise automatically when finished, Denoised / Raw switch, Denoise now (when finished or
  paused) and a status line; saved between runs. Save PNG… saves the denoised image when it
  is shown (denoising first if needed) and suggests a `… denoised.png` name. The overlay
  says "· denoised".
- The opt-in real-world path-tracer test (`pt_real.rs`) takes resource packs and a texture
  size cap, and with LabPBR maps also times and saves the path view with PBR off and the map
  views. Real-world and real-pack timings are in the path-tracer docs. It also meshes the
  selection's entities, takes a camera (`AKTIS_TEST_CAMERA`) and, built with `denoise`,
  times denoising a 64-spp image; end-of-M4 numbers are in the path-tracer docs.
- Documentation system (`docs/`), `CLAUDE.md` agent guide, and ADRs 0001–0005.
- GitHub Actions: CI on macOS and Windows, docs check, tag-based releases; Dependabot.

- Shader-pack census test (`aktis-sp/tests/pack_census.rs`, opt-in with
  `AKTIS_TEST_SHADERPACK`): every `world0` stage of a pack through glslang → naga → MSL and
  HLSL, plus BSL's `gbuffers_terrain` as a GPU render pipeline (M5 spike; BSL v10.1.8: 59 of
  63 stages compile with the spike patch).

- Shader-pack loading (`aktis_sp::ShaderPack`): zip or folder packs, dimension folders,
  option discovery, preprocessed `shaders.properties` (program enables, custom uniforms),
  programs with their fallbacks, and the macros Iris defines (`MC_VERSION` 260300 for 26.3).

- Shader-pack program compiler (`aktis_sp::ProgramCompiler`): directive comments, glslang
  preprocessing, a token patcher from legacy to core GLSL (ADR 0014), SPIR-V and validated
  naga modules with one layout per program (uniform block offsets, texture/sampler bindings,
  vertex input and varying locations, draw buffers, consts). BSL v10.1.8: every program of
  its default pipeline compiles; errors name the pack file and line.

- Saved block and sky light (`BlockGrid::light`): `BlockLight` / `SkyLight` of every section
  of the loaded chunks, with rules for the arrays the game leaves out; `LoadStats::unlit`
  counts chunks saved without light.

- Shader-pack geometry: the mesher records each quad's block (`QuadOrigin`); a 2D block
  atlas with per-tile mips and LabPBR atlases (`aktis_sp::atlas`); `block.properties` block
  ids (`aktis_sp::block_ids`); pack vertices with Iris's terrain attributes, saved light and
  block ids (`aktis_sp::geometry`, ADR 0015).

- Shader-pack uniforms (`aktis_sp::uniforms`): ~100 built-ins computed from the scene
  (camera, sun on the game's daily arc, still-image time and weather, saved light at the
  eye), per-draw matrices, the custom-uniform expression language of `shaders.properties`,
  and std140 block writing by name (ADR 0016). Terrain `gl_Vertex` is camera-relative, as in
  Iris.

- Shader-pack pipeline runner (`aktis_sp::runner::ShaderPackRenderer`): colour buffers
  with pack formats, Iris's clears and main/alt ping-pong, history buffers, depth copies,
  terrain (with the cutout alpha test) → deferred → water → composite → final → upright
  output; blend and alpha-test properties, `texture.noise`, a generated lightmap and
  shadow stand-ins. BSL's whole default pipeline builds and runs.

- Shader-pack sky: the sky disc, stars, sun and moon for `gbuffers_skybasic` and
  `gbuffers_skytextured`, with the sun and moon textures from the client jar (26.x
  `celestial/` and older layouts). BSL draws its sky, clouds and sun.
- Shader packs in the app: Render → Shader Pack with a pack picker per instance (its
  `shaderpacks/` plus added packs), Rescan, Reload, build status and a Problems list. Packs
  compile on a worker thread while the preview shows; the view is live while moving and
  renders 16 warm-up frames when still; Save PNG… saves the pack's image. `--shaderpack
  <path>` renders with a pack for one run.
- `RenderEngine::warm_up` for real-time engines with a warm-up; `ShaderPackEngine` is a
  working engine; `aktis_sp::find_packs`.
- Opt-in real-world shader-pack test (`aktis-sp/tests/pack_real.rs`): renders a save with a
  pack and saves a PNG. BSL v10.1.8 renders the scene recognizably by day and night.

### Changed
- The Project panel's Radius is now **Detail radius**; the budget message says "Detail
  radius lowered…".
- Water at the edge of the selection no longer dips: blocks past the edge count as
  unknown rather than air when shaping the water surface.
- The Project panel's warning above radius 32 is replaced by the memory estimate.
- Shader packs need much less memory on big worlds: pack vertices are 44 bytes instead of
  52 (`mc_Entity` and `at_midBlock` are stored as integers; packs still read the exact
  values), and the world is turned into pack vertices and uploaded section by section
  instead of all at once. Radius 64 on the test save with BSL: 5.6 GiB instead of
  13.4 GiB, the build no longer peaks at 18.6 GiB, and it takes ~5 s instead of ~6–7 s.
- Worlds load faster: chunks are parsed in parallel (radius 64 on the test save: 0.66 s →
  0.25 s), with the same result as before.
- Only the engine in use keeps world geometry on the GPU (ADR 0020): a load builds the
  mesh and quad grid only for the Preview / Path Tracer engines, the CPU mesh isn't kept
  (shader-pack builds mesh on their own thread), and switching engine frees the old
  engine's geometry and builds the new one's in the background ("Building the world's
  geometry for this engine…"). Radius 64 on the test save: 6.2 GiB instead of 14 GiB
  with BSL. The Loaded box shows Preview, Path tracer and Shader pack memory separately.
- Meshing drops the vertex lists' spare capacity (the CPU mesh is ~30 % smaller).
- "Preparing <pack>…" no longer claims the preview is shown meanwhile (the Shader Pack
  engine keeps no preview geometry).
- The Render panel's shader-pack hover texts no longer say packs have no shadows.
- Shader packs get the game's fog colour as `fogColor` (and colortex0's clear): plains fog
  `#C0D8FF`, moved towards the sky colour at short render distances. It used to be the sky
  colour, so terrain that Complementary fades out at the render-distance edge stood out
  against the sky below the horizon. BSL's horizon is paler, as in game.
- Shader packs: `modf` and `frexp`, Iris's core uniforms and attributes used without a
  declaration, and `gl_VertexID`/`gl_InstanceID` now compile. Every enabled Complementary
  program except the Distant Horizons ones compiles, including its clouds pass.
- Shader packs: textures a program never uses are dropped, and textures sampled the same
  way share one sampler, so packs that declare many textures fit Metal's 16 samplers per
  stage. Complementary Reimagined now builds and draws terrain (no clouds or shadows yet);
  BSL's image is unchanged.
- Roadmap: M6 (shader-pack compatibility) planned and started; the shader-pack
  compatibility table records Complementary r5.10's census in detail.
- README and docs: M5 status (BSL renders), shader-pack performance and compatibility table.
- Shader packs sample the block atlas raw (gamma-encoded), like the game's textures, instead
  of as sRGB (packs linearize it themselves).
- Shader-pack geometry pulls atlas UVs 1/16 px into their tile, so faces no longer
  sample the neighbouring texture at their edges.
- Roadmap: M4 and M5 (shader packs MVP) marked done.
- `AssetStack::push` now opens the source and returns a `Result`.
- README: current status (M1–M4 done) and feature list instead of the M0 placeholder.
- `World::open` now reads `level.dat` and fails on a corrupt one.
- The default camera pitch is now +20 (looking slightly down) instead of −20 (up).
- Mesh vertices are now 16 bytes with section-local positions and no index data (half the
  memory).

### Fixed
- The app's saved state (`app.ron`) never restored: the timeline's `in`/`out` failed to
  decode from RON, so every start fell back to the defaults (engine, shader pack choices,
  scene, timeline, queue…). Saved states written by earlier builds now restore too.
- The shader-pack status reports 0 s compiling when the compiled pack is reused (it showed
  the few nanoseconds the reuse took), as documented.
- A shader pack whose programs need more samplers per stage than the GPU allows (16 on
  Metal; Complementary needs 24) crashed in wgpu; those programs are now skipped and listed
  as problems.
- Shader-pack buffers with formats that have no alpha (`RGB16F`, `R11F_G11F_B10F`, …) kept
  an alpha channel; they now read alpha 1, as in the game.
- Cargo no longer warns about the unused `workspace.package.homepage` field (it duplicated
  `repository` and no crate inherited it).
- The opt-in real-model test (`model_real.rs`) failed on resource packs that ship a stray
  blockstate for a block the game doesn't have; such blockstates are now reported only.
- The opt-in real-world path-tracer test compared the path view instead of the albedo view
  with the preview (broken since the path view became the default).
- Blocks saved in their default state (26.x stores them as a bare name without properties)
  were invisible: grass blocks, logs, deepslate, tall plants and more. Missing properties now
  get default values before the model is chosen (`BlockStateDef::fill_defaults`).
- The grass block's green side overlay (and other faces drawn over a coplanar face) was
  hidden by the depth test.
- Right-drag look left the cursor wherever the mouse ended up, often at the window edge; the
  cursor is now hidden and held in place during the drag and reappears where it started.
- The app viewport showed the preview too dark and saturated (sRGB decoded twice); egui now
  gets a non-sRGB view of the output.
- Model faces whose `texture` omits the `#` (vanilla `heavy_core`) now resolve as texture
  variables instead of as a texture named `minecraft:all`.
