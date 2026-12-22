# Path tracer (`aktis-pt`)

## Purpose

Photoreal, progressive, GPU path tracing of Minecraft scenes, with PBR materials.

## Status

**Working** (ADR 0056: viewport passes split into bands that span frames, no new work while the GPU is busy, and a sample limit for the preview samples; M2 and M3 scope: LabPBR normal maps, specular materials and emission maps, tested
with a real pack; M4: denoising, block light, glowing blocks as lights, water and fog). Working: the acceleration structure (`accel::QuadGrid`) with a CPU
reference traversal, laid out chunk by chunk in slot pools so a live reload swaps chunks in (M22 task 5, ADR 0051); the `PathTracer` engine with GPU upload, the WGSL traversal and the
**path-traced view** (sun disk with soft shadow rays, Preetham sky, diffuse bounces,
accumulation and tonemapping) and the **albedo view** (matches the preview); selectable in
the app, with M2 materials: cutout holes on every ray, tinted see-through translucent
blocks, glowing emissive surfaces. PNG export (`aktis_render::export`) and the app's
path-tracer controls work too. M4: the **denoiser features** (first-hit albedo and
normal, see "Denoiser features") and **denoising** with OIDN in the engine (see
"Denoiser"), with Denoise controls in the app (`docs/subsystems/app.md`). Performance: see
"Performance" below. M8: the engine's data is uploaded only while it is in use (ADR 0020),
and far terrain is traced as a heightfield beyond the quad grid (task 7, see "Far terrain";
ADR 0019, [far-terrain.md](far-terrain.md)). M11 (done): **depth of field** with a
thin lens (task 1, see "Camera ray"; ADR 0025); lens shift (task 4: `right.w`, `up.w`); orthographic (task 5: `projection`); fisheye, stereographic, 360° and panoramic slot (task
6: `wide_dir`); VR stereo (task 7: `ods_ray`); motion blur (task 8: `set_camera`). Built from the textbook thin-lens model and
Shirley–Chiu disk mapping; Chunky's code (`Camera` dof / subjectDistance) was not read.
M12 (in progress, ADR 0026): the **Nishita sky** (task 1, see "Sky and sun"); the sky models
now live in `aktis_render::sky`, re-exported as `aktis_pt::sky`; **moon and stars** (task 10,
see "Sky and sun" → "Night lighting"); **clouds** (task 8, see "Sky and sun" → "Clouds").
M13 (in progress, ADR 0027): **waves**, **clarity and colour**, **murky water** and the
**water plane** (see "Water"). Chunky's WaterShadingStrategy, SimplexWaterShader,
waterPlane* and waterVisibility settings were read for behaviour only; no code was copied.
M14 (done, ADRs 0028 and 0029): **material overrides** (see "Material overrides"),
**refractive glass**, **subsurface scattering**, the **light grid** with light and sun
sampling modes, and **map-only emitters** as lights (see "Glowing blocks as lights"). Chunky's
Material, MaterialsTab, EmitterSamplingStrategy, SunSamplingStrategy, emitter grid,
transmissivity cap and subSurfaceScattering were read for behaviour only; no code was copied.
M15 (done, ADRs 0030–0033): a choice of **tonemapper** (task 2; `[post]`, see "Path view" →
Output), radiance for **float and 16-bit export** (task 1: `DenoiseInput::hdr`,
`DenoisedImage::hdr`, see "Denoiser"), **several passes per frame** within a time budget
(task 8, see "Frame budget"), and **render passes and light groups** (tasks 3–4, ADR 0031,
see "Render passes and light groups"), **render dumps** with a seed offset (task 6, ADR
0032, see "Render dumps"), **adaptive sampling** (task 7, see "Adaptive sampling") and
**tiled rendering** (task 9, ADR 0033, see "Tiled rendering").
M17 task 4 (ADR 0037): **props** are traced from a prop layer beside the grid (see "Props").
M18 task 3 (ADR 0039): the **clip box** (see "Clip box").
M20 task 5 (ADR 0045): a **depth feature** (see "Denoiser features") and **temporal
denoising** of animation jobs (see "Temporal denoising").
M22 task 6: **far lights**, glowing far columns in the light set (see "Glowing blocks as
lights" → "Far lights").

## Design

### Geometry: quad grid (`accel`, Working)

The path tracer traces the **preview's quads** (`WorldMesh`), so geometry matches the preview
by construction (ADR 0007).

```text
QuadGrid::build(&world_mesh)              quads → parallelograms, sorted into bricks/cells
grid.trace(&ray, t_min, t_max, faces, accept) → Option<Hit { quad, t, ab, uv, front }>
```

| Piece | Detail |
|---|---|
| Quad (56 B, `Pod`) | `origin` = corner 1, `edge_a` = c2 − c1, `edge_b` = c0 − c1 (f32, relative to the mesh origin); UV origin unorm16×2, UV edges snorm16×2; layer; the mesh vertex's colour/flag bytes. Front normal `edge_a × edge_b`. Mesh quads whose corners/UVs are more than two fixed-point steps off a parallelogram (sloped fluid surfaces and their trapezoid sides) are stored as **two triangles** split like the preview draws them (0-1-2 with origin corner 1, 0-2-3 with origin corner 3), flagged with `TRIANGLE_BIT` (bit 18 of `layer`; the pass is bits 16–17) and counted in `stats.skewed` (ADR 0007 addendum). `quads + degenerate = mesh quads + skewed` |
| Order | Quad index = preview draw order: opaque pass, then cutout, then translucent; sections in mesh order |
| Grid | Coarse `u32` per 8³ brick (offset into brick data or `EMPTY_BRICK`), index `x + dims.x·(y + dims.y·z)`. Brick data: 16 mask words (bit `x + 8y + 64z`), start offsets of occupied cells in bit order, one end offset. Lists: quad indices. Cell (0,0,0) is at `grid_min` (blocks from the mesh origin). |
| Cell assignment | Every cell the quad's box touches; half-open along non-flat axes, both neighbours along a flat axis (a face on a block border is in both cells). A unit block face is in 2 cells. |
| Traversal | Clip to the grid box; DDA over bricks, skipping empty ones; DDA over the brick's cells; test each occupied cell's quads; return when the nearest accepted hit is within the current cell |
| Hit rule | Inside the parallelogram (α, β in 0..1 ± 10⁻⁵), and α + β ≤ 1 for triangles; `t_min ≤ t ≤ t_max`; `Faces::Front` skips back faces (matches the preview's culling), `Faces::Both` hits both sides; `accept(quad, uv)` (alpha test) is asked only about hits that would become the nearest; ties within `max(1e-4, 2e-6·t)` go to the higher index (coplanar overlays win, as in the preview) |
| Layout (M22 task 5, ADR 0051) | `GridLayout`: the grid is chunk-aligned with a ring of `RING` = 16 blocks (one chunk) round the selection. Each chunk column owns 2 × 2 × H/8 bricks, listing the quads of the chunk and its 8 neighbours. Quads, brick data and lists each sit in one slot pool (`RangeAlloc`) with one slot per chunk; offsets inside them are absolute. The water plane's clip (`plane_clipped`) stays inside the ring (`grid_min.w` = `RING`) |
| Build | Parallel (rayon): per chunk, its quads (in mesh order), its bricks' (cell, quad) pairs, sort, emit into its slots. A hand-made mesh that isn't in chunk order is sorted into a copy first |
| Update | `QuadGrid::update(&mesh, &chunks)` / `GridLayout::update` → `GridPatch`: frees the changed chunks' slots, rebuilds their quads and the bricks of them and their neighbours, and grows a pool by a quarter (or by what's missing) when it is full. `UpdateError`: `Outside` (a chunk with quads past the grid; one without is skipped), `Height`, `TooLarge` (a pool past the device limit), `NoWorld`. Test: `updating_chunks_traces_like_a_fresh_build` |
| Moved box (M22 task 1) | When the mesh's selection (with its meshed chunks and the ring, as `build` sizes it) covers other chunk columns, `update` first moves the box: kept columns keep their slots and their 2 × 2 brick columns (copied into a coarse table of the new size), columns left outside free their slots, new ones start empty; the height stays. The changed chunks (entering, leaving, re-meshed, their ring) then patch as usual. Test: `a_moved_selection_traces_like_a_fresh_build` |
| Reference | `trace_brute_force` tests every quad; tests compare the two |

Measurements: `cargo test --release -p aktis-pt --test accel_real -- --nocapture` with the
real-asset variables (see `docs/dev/testing.md`) prints memory, build time and CPU trace
speed for a real world; generated-world numbers are under "Performance".

### Engine (`PathTracer`, Working)

```text
PathTracer::new(gpu)
pt.upload_world(gpu, &quad_grid, mesh.origin, assets.textures())   replaces the world
pt.update_world(gpu, &mesh, &chunks, assets.textures())   swaps chunk columns in (M22 task 5)
pt.render(gpu, &FrameInput)   one pass, or several with a frame budget (compute dispatch, 8×8 workgroups)
pt.read_features(gpu)         Option<Features { size, albedo, normal, coverage }>: means so far (blocking)
pt.apply_post(gpu, &scene)    redraws with the scene's look (exposure, tonemapper, light-group mix), no new samples
pt.has_passes()               the accumulation has pass layers (settings.passes, path view)
```

| Piece | Detail |
|---|---|
| Shader | `shaders/trace.wgsl`: `trace()` is a line-by-line port of `QuadGrid::trace` (keep them in step); `BIG = 1e30` replaces infinity. A unit test validates it with naga, so CI (no GPU) catches WGSL errors. No writes to a vector component with a runtime index (`v[k] += …`): FXC, the DX12 compiler, rejects them, so `dda_step`/`dda2_step` update `cell`/`t_next` with a masked `select`. |
| Call sites | Metal inlines every call, so `path_radiance` keeps one copy of the next event estimation: each event (fog or murky-water scattering, a cloud box, a surface) sets up a `Shading`, then one block samples the sun, the image sky and the glowing quads (`event_bsdf` gives scattering its medium's phase `g`). `sample_lights` runs every light mode through one `light_sample` call. This cut the inlined kernel from about 60 000 to 17 000 lines and the Metal pipeline build from 13 s to 1.7 s (M-series Mac). The unit test `heavy_functions_are_inlined_few_times` holds `trace_scene` to 8 copies, `transmittance_to` to 3 and `light_sample` to 1. |
| Bindings | Uniform `Frame` (camera rig, grid min/dims, quad count, size, sample index, view, sun, sky, exposure scale, sun irradiance, max bounces, roulette start, LabPBR flag `config.z`); read-only storage: quads, bricks, brick data, lists; block texture array + sampler (shared `aktis_render::textures`; animated layers rewritten per frame, M20 task 2, see render-core.md "Animated textures"); output storage texture; read-write accumulation buffer (`vec4<f32>` per pixel, `DeviceLimit` if it exceeds the storage-buffer limit); bindings 10, 11: LabPBR `_n` and `_s` arrays (same layers as the block textures, linear; 1×1 defaults and flag 0 when the world has no maps, so the shader returns `DEFAULT_NORMAL`/`DEFAULT_SPECULAR` without sampling); binding 12: read-write feature buffer (two `vec4<f32>` per pixel, see "Denoiser features"; `DeviceLimit` like the accumulation); binding 13: the light set (`array<vec4<u32>>`: light blocks, quads, grid cells and cell entries, far grid cells and entries, see "Glowing blocks as lights"; one zeroed record without lights); binding 14: the far terrain (`far::FarField`, one buffer; 4 zero bytes without, see "Far terrain"); binding 15: the lens mask CDF (`R32Float` texture, see "Camera ray"; 1×1 for a round lens); bindings 16, 17: the sky texture (`Rgba16Float`: the Nishita table, or an equirectangular sky map for solid, gradient and image skies; 1×1 stand-in for Preetham) and its linear sampler (repeat in `u`, clamp in `v`) (M12); binding 18: the image sky's sampling table (`R32Float`, 1×1 when unused); binding 19: the moon's texture for the current phase (`Rgba8UnormSrgb`, M12 task 10); binding 20: the cloud map (`R8Unorm`, M12 task 8; 1×1 clear without one); binding 21: the per-quad info (`Rg32Uint`, `QUAD_INFO_WIDTH` 4096 texels per row, one texel per quad: x = material entry (bits 0–7) | (light block + 1) << 8, y = f32 bits of the quad's share of its block's power; M14); binding 22: the material table (uniform, 256 × 32 B, see "Material overrides"); bindings 23, 24: the prop table (uniform) and prop quads (read-only storage, see "Props"); binding 25: the read-write depth feature (`vec2<f32>` per pixel while recorded, else one entry; M20 task 5, see "Denoiser features"). 10 storage buffers in all: the device is opened with the adapter's limits (Metal 31 per stage, DX12/Vulkan more). Frame: `params.y` = total light power, `lights.x` = light blocks to sample (0 = light sampling off), `lights.w` = light mode (0–3), `light_layout` = (first quad record, first cell, first cell entry, near quad count), `light_grid` = (grid corner xyz, cell size; 0 = no grid), `light_dims` = grid cells per axis, `far_light_grid` = (far grid corner x, z, cells in x, z), `far_light_misc` = (first far grid cell record or 0, first far light block) (M22 task 6), `config2` = (sun mode, 1 = refractive materials, 1 = any override), `config3` = (block light strength, transmissivity cap) (M14), `lights.y` = water texture layer + 1 (0 = no water); `water` = (clarity, murk, the plane's mesh-relative surface y, unused), `water_color` = the custom colour or plains water (linear), `water_misc` = (flowing-water layer + 1, the plane's texel, plane mode 0 off / 1 everywhere / 2 outside only, 1 = custom colour), `waves`/`wave_frac`/`wave_cell` = `aktis_render::water::Waves::uniform` (M13); `fog` = (density, falloff, base, g), `fog_color` = (albedo, fog layer count), `fog_layers` = 4 × (height, thickness, density, 0) (M12 task 9); `far_min`, `far_dims`, `far_misc` describe the far terrain (`far_dims.x` = 0: none; `far_misc.w` = where the columns' light words start); `lens` = (lens radius, focus distance, 1 = sample the lens mask, eye separation for the VR projections) (M11); `motion.x` = camera snapshots across the shutter (0 = no motion blur), `shutter` = 8 × (eye, forward, right, up) (M11 task 8); `sky_mode.x` = sky model (0 Preetham, 1 Nishita, 2 sky map), `sky_mode.y` = 1: transparent background, `sky_mode.z` = 1: importance-sample the image sky, `sky_rot` = world → map rows, `sky_scale` = (sky intensity, sky seen multiplier, sun-disk seen multiplier or 0 when hidden, unused) (M12); `light` = (direction of the directional light, 1 when it is the moon), `moon` = (seen radiance of a white texel, tan of the angular radius), `night` = (glow, star brightness) (M12 task 10); `clouds` = (mesh-relative bottom, box height, column width, 1 = on), `cloud_grid` = (texel (0, 0)'s corner x, z, reach, alpha) (M12 task 8); `sun_light`/`sun_disk` hold the directional light's irradiance and disk radiance; `projection` = (0 perspective, 1 orthographic, 2 fisheye, 3 stereographic, 4 equirectangular, 5 panoramic slot, 6/7/8 ODS left/right/stacked; orthographic view height; angle per pixel, `CameraRig::pixel_angle`; fov_y in radians) (M11) |
| Output | `Rgba8Unorm` storage texture (`STORAGE_BINDING \| TEXTURE_BINDING \| COPY_SRC`) holding sRGB-encoded values, the same convention as the preview's display view; recreated on resize |
| Chunk updates (M22 task 5, ADR 0051) | `update_world` keeps the uploaded `GridLayout`, patches its pools (buffers are `COPY_SRC`, grown by a copy into a bigger buffer within `max_storage_buffer_binding_size`), writes the changed slots and the whole coarse table, recreates the quad-info texture when it grew, rebuilds the light set whole and restarts accumulation. On `TooLarge` the world is cleared and the app rebuilds it. A moved grid (M22 task 1) gets a new coarse-table buffer when its size changed and the new `grid_min` / dims in the frame uniform (`a_moved_selection_traces_like_a_fresh_upload`: 0 bytes differ). Bit for bit like a fresh upload without glowing blocks; with them the light set's order changes, so equal within noise (`updating_changed_chunks_traces_like_a_fresh_upload`: means 18, 21, 29 both) |
| Grown textures (M22 task 2) | `set_textures(gpu, textures)`: replaces the texture array, the LabPBR maps, the animator, the per-layer emission and the water layers, rebuilds the light set and restarts accumulation; the quad grid stays, as old layer numbers keep their textures |
| Limits | `upload_world` fails with `DeviceLimit` if a buffer exceeds `max_storage_buffer_binding_size`/`max_buffer_size`; with no world (or no quads) only the sky is drawn |
| Bands | A pass is split into bands of rows of at most `MAX_PIXELS_PER_DISPATCH` (2¹⁹ ≈ 524 k) pixels, a multiple of the 8-row workgroup; each band is its own submission, selected by a dynamic offset into a small uniform buffer of `(first_row, end_row)` pairs written once per size. No single submission runs long enough to trip the Windows GPU watchdog (TDR, ~2 s) on slow GPUs or big images. 1280×720 = 2 bands, 3840×2160 = 16 |
| Progress | `progress()` = whole passes / target; `reset()` restarts (the next pass overwrites the sums, features included). `set_sample_limit(Some(n))` (`RenderEngine`, ADR 0056) stops tracing at `n` for now (the viewport's preview samples); `progress()` still reports the target, and the scheduler compares against the limit. Target: `settings.target_spp` (default 256) for the path view and the AOV views (`PtView::is_progressive`), 1 for the other debug views |
| Settings | `PathTracerSettings { view: Path \| Albedo \| NormalMap \| SpecularMap \| AlbedoAov \| NormalAov, target_spp, max_bounces (5), pbr (true), light_mode (One), light_cell (8), sun_mode (Fast), transmissivity_cap (1) }`; the M14 fields: see "Glowing blocks as lights" and "Refractive glass" (`light_cell` 0 = no grid, tests only); `pbr` = use the LabPBR maps in the path view when the world has them (`has_pbr_maps()`): frame flag `config.w` = maps bound and `pbr`, while `config.z` (maps bound) keeps the map views working with PBR off; off runs the no-maps integrator, so the image equals the world without maps; changing view, bounces or `pbr` needs a reset (the app invalidates the viewport); a higher `target_spp` just continues. The app's controls: `docs/subsystems/app.md` |
| Alpha | `accept`: opaque quads always; cutout where alpha ≥ 0.5; translucent where alpha > 0 (sampled at the hit's mip level) |
| Mip level | Path view and AOV views: level 0 (full-resolution texels; jittered samples anti-alias). Debug views: estimate of the preview's level: pixel footprint `t · (2·tan(fov/2)/height) / abs(cos θ)` × UV per block × layer size, `log2` |

**Path view** (default), one sample per pixel per pass:

| Step | Detail |
|---|---|
| Camera ray | Jittered position inside the pixel (anti-aliasing); PCG random numbers seeded by pixel index, sample index and the animation frame (`FrameClock::frame`, in `lights.z`; M7). Frame 0 and stills add nothing to the seed, so still images are unchanged; every other frame gets its own noise, and the same frame always renders the same image. Thin lens (M11, `camera_ray`, mirror of `CameraRig::lens_ray`; ADR 0025): with `camera.aperture` > 0 the ray starts on a disk of that radius round the eye in the `right`/`up` plane (Shirley–Chiu concentric mapping of two more random numbers) and aims at the pinhole ray's point on the focus plane (`focus_distance` along `forward`), so that plane stays sharp. Aperture 0 draws no extra numbers: pinhole images are bit-identical to before. Lens shift (M11 task 4): `image_window` adds `2·shift` (image heights) to the pixel's place on the image window (`right.w`, `up.w`), as `CameraRig::ray_dir`. Orthographic (M11 task 5; `Frame.projection`: x = 1, y = view height in blocks): `pinhole_ray` (mirror of `CameraRig::ray`) starts every ray on the camera's plane, `height / 2` per half image height off the eye, pointing along `forward`; the thin lens then works from that start. Texture mip levels use a constant pixel footprint (`height / image height`) instead of one growing with distance. Wide projections (M11 task 6): `wide_dir` (mirror of `CameraRig::wide_dir`) gives the direction from the eye; no lens, no shift; mip footprint = distance × `projection.z`. A fisheye's pixels past 180° from the view direction get a zero direction and are drawn black (empty denoiser features) in every view. VR stereo (M11 task 7): `ods_ray` (mirror of `CameraRig::ods_ray`) offsets each ray's start by half the eye separation (`lens.w`) × cos(latitude), sideways from its direction; stacked puts the left eye on top. Motion blur (M11 task 8; ADR 0025): ray generation reads the camera from private `cam_*` values that `set_camera` fills per sample: the frame's camera, or, when `FrameInput::shutter` holds cameras that move (`shutter_uniform`; equal snapshots count as none), the camera at one more random time, linear between the two nearest snapshots with the basis made orthonormal again. Only the path and AOV views blur; no extra random number is drawn without motion, so those images are unchanged. The lens applies to the path and feature views only; the albedo and map views use `pinhole_ray` (one fixed sample per pixel). Aperture shapes (M11 task 3, `lens`): a circle uses the concentric mapping; every other shape is a `LensMask` of 256² weights over the unit lens square, rasterized in code (`LensMask::shape`: hexagon flat on top, pentagon and five-pointed star with a corner/point up, a Gaussian with σ = 0.4) or from the user's image (`LensMask::from_luma`, set with `PathTracer::set_aperture_mask`). The engine uploads its CDF (each row's conditional, then the row marginal) when the shape or mask changes; `sample_lens_mask` finds a row and a column by binary search and a uniform point inside the texel, so lens points are importance-sampled by the mask. Behind the focus plane the bokeh is the shape upright, as the image shows it. A Mask shape without a mask is a circle. Built from the shapes' geometry; Chunky's `ApertureShape` and its mask images were not used |
| Hit | Both faces of every quad are surfaces; geometric normal n_g = `edge_a × edge_b`, flipped towards the ray; shading normal n = n_g, or from the normal map when the world has LabPBR maps (see "Normal mapping" below); colour c = texture (level 0) × tint, linear, alpha a = texture alpha. Cutout texels with a < 0.5 (and fully clear translucent texels) are skipped by the traversal itself, for camera, shadow and bounce rays alike |
| Fog | In the air, when `fog.density` > 0 (see "Fog"): a free-flight distance per segment; an event before the next surface scatters there (× fog colour) with the HG phase function: sun and light samples, then a phase-sampled bounce |
| Water | Water surfaces (see "Water") aren't translucent blocks: the ray reflects with the Fresnel probability or refracts, switching the medium; inside water each segment multiplies the throughput by `exp(−σ d)`. Not bounces (counted with pass-throughs, at most 16) |
| Translucent | With probability a the hit is a diffuse surface of colour c; otherwise the ray continues straight on (no refraction), throughput × c. Quads with a refractive override refract instead (see "Refractive glass"). Pass-throughs aren't bounces; at most 16 per path. Rays that haven't bounced (camera rays, also through glass) still see the sun disk |
| Emission | Each surface hit adds `throughput × c × light/15 × 4` (`EMISSION_RADIANCE`), light = the vertex's 0–15 level (lava 15, model elements with `light_emission`, blocks lit by their state from the block light table in `render-core.md`: glowstone, torches, lit furnaces…). With LabPBR maps: `max(light/15, e) × 4`, e = the `_s` alpha's emission (0–254 → 0–1, 255 = none), so a map can make any texel glow but never dims a glowing block (`aktis_pt::color::emission`). Counted fully on camera rays (bounce 0); after a bounce, a quad that light sampling can pick is weighted by MIS against it (power heuristic, see "Glowing blocks as lights") |
| Lights | When the world has glowing quads: at every surface vertex one shadow ray to a point on a light picked by power (see "Glowing blocks as lights"), weighted by MIS against the BRDF (full weight at the last vertex) |
| Sun | At every hit a shadow ray towards a uniformly sampled point of the sun disk (cone of radius `sun.angular_diameter / 2`; the exact direction for 0) → soft shadows; adds `throughput × c × E_rgb · T · max(n·l, 0) / π` (only if also n_g·l > 0: light from below the real surface never counts), `E_rgb` = sun irradiance after the atmosphere (see Sky and sun). With LabPBR maps: `throughput × f(v, l)·(n·l) × E_rgb · T × w`, f = the material's BRDF (see "Materials" below), w = power-heuristic MIS weight against BRDF sampling (1 for a point sun). Transmittance T: 0 at the first opaque/cutout surface, × (1 − a)·c per translucent layer (the expected value of the path choice, so shadows through glass are smooth); up to 16 layers |
| Bounce | Without maps: cosine-weighted direction around n (Duff et al. basis), throughput × albedo (Lambert BRDF × cos / pdf). With maps: sampled from the material's lobes, throughput × f·cos / pdf (mixture pdf). A direction below the geometric surface (n_g · d ≤ 0, possible with a tilted n) ends the path (absorbed); up to `max_bounces`; Russian roulette from the 3rd bounce (survival = max throughput channel, 0.05–0.95) |
| Transparent background (M12 task 5) | With `sky.transparent` a path whose camera ray reaches the sky without scattering (bounce 0, also through glass and water) adds nothing and has coverage 0; every other path 1 (outside a fisheye's circle: 0). Fog scattering before the sky counts as covered, so the mean coverage is 1 − the fog's transmittance; glass a ray passes stochastically gives its alpha. Coverage accumulates in `features[2i + 1].w`. The colour is then premultiplied: the output un-premultiplies the mean before tonemapping and stores the mean coverage as alpha (`color::display_rgba`, the CPU mirror). Bounces still see the sky, so lit surfaces are unchanged |
| Sky | A ray that hits nothing adds `throughput × sky_radiance(dir)` (Preetham, Nishita or a sky map, see "Sky and sun"); nothing if it leaves the world under water. Camera rays (bounce 0) also add the sun disk's radiance inside the disk (also through water). Rays that haven't bounced (seen directly, also through glass and water) take the seen multipliers instead (M12 task 6): sky × `sky.seen_intensity`, disk × `sun.seen_intensity` (0 with `sun.draw_disc` off); shadow rays and bounces keep the lighting values, so lit surfaces don't change. Bounce rays: without maps they don't (the shadow rays already count the sun); with maps a bounce ray inside the disk adds it × the MIS weight of its BRDF density against the sun's (1/Ω). After a water event since the last bounce: reflections only → the disk counts fully, any refraction → not at all (ADR 0013) |
| Offset | Secondary rays start 10⁻³ blocks off the surface along the geometric normal |
| Features | At the first surface the path scatters at: albedo and shading normal (see "Denoiser features"); no random numbers used, so the image is unchanged |
| Output | NaNs dropped, radiance clamped to 10⁶ (the sun disk is ~4·10⁴ and must pass); added to the accumulation; mean × `2^camera.exposure` → the scene's tonemapper (`[post]`, `frame.config2.w`; ACES by default, see [render-core.md → Tonemappers](render-core.md#tonemappers-tonemap-m15-task-2)) → sRGB → output (ADRs 0008, 0030; CPU mirror `aktis_pt::color::display_look`). The features are added to the feature buffer in the same pass |

### Clip box (M18 task 3, ADR 0039, Working)

| Piece | Detail |
|---|---|
| Uniform | `Frame::clip_min`, `clip_max` (vec4, mesh-relative faces `lo .. hi + 1`, w = 1 when on), from `aktis_render::preview::clip_uniform(&scene.clip, origin)` |
| Test | `clipped(quad, p)`: `p` moved 1/256 block against the quad's normal (`normalize(cross(a, b))`), clipped when outside `[min, max)` on any axis |
| Where | In the traversal: `consider` (grid quads) before a hit is accepted, `far_cell` (far terrain at the cell's hit point), `trace_props`. A rejected hit lets the ray go on, so camera, bounce and shadow rays all pass through cut blocks: they don't show or cast shadows |
| Lights | `light_sample` returns 0 for a light block outside the box, so it doesn't light the scene |
| Not clipped | The water plane, clouds, the sky |
| Tests | `a_clipped_block_casts_no_shadow` (GPU) |

### Props (`props`, M17 task 4, ADR 0037, Working)

Props (players and armor stands placed by hand) change while the world doesn't, so they stay
out of the quad grid: a prop edit rebuilds only a short list.

| Piece | Detail |
|---|---|
| `PropLayer::build(&PropMeshes)` | The props' quads in the grid's `Quad` layout (opaque, cutout, translucent per prop; skewed quads split into triangles), and one `PropBox` per prop with quads: its bounds padded 10⁻³ and its quad range. At most `MAX_PROP_BOXES` (= `MAX_PROPS`, 64) |
| GPU | Binding 23: uniform `PropTable` = count (padded to 16 B), then 2 `vec4` per prop (`lo`, first quad as bits; `hi`, end quad as bits). Binding 24: the prop quads (one zeroed quad when none) |
| Upload | `render` calls `prepare_props`: the `PropSource` (set with `set_prop_source`) meshes the scene's props when they changed; the layer is rebuilt, uploaded, and the accumulation restarts. `upload_world`, `clear_world` and a new source mark the layer stale |
| Trace | `trace_props` (CPU mirror `PropLayer::trace`): slab test per box against the nearest hit so far, then each quad as `consider` tests grid quads (both faces when asked, alpha test). `trace_scene`: grid, then props up to the grid's hit, then far terrain up to the nearest, then the water plane. Skipped when the count is 0 |
| Hits | Carried like far hits: `quad = FAR_QUAD`, the quad in `fq`, so shading samples its texture but it has no per-quad info: no material override, not a light |

- **Checked:** `boxes_cover_each_prop_and_the_nearest_wins` (CPU layer) and
  `props_are_traced_and_match_the_preview` (GPU: a blue-skinned player prop in the albedo
  view matches the preview, and moving it leaves the sky).

### Far terrain (`far`, M8 task 7, Working)

`FarField::build(&far_terrain, &lod_palette, mesh_origin)` packs the far columns
into one `u32` buffer; `PathTracer::upload_far` / `clear_far` (cleared with the world too).

| Piece | Rule |
|---|---|
| Data | Max top per 8 × 8 chunk group, per chunk (first column, level, max top), per column (surface top and water top, 16 bits each + 2048; the surface block's sRGB colour in its column's biome; the biome's water tint, M10; its gaps' first record and count, M22 task 4), then one light word per column (M22 task 6, see "Far lights"), then the gap records (3 words each: the underside's y and the lower span's top, + 2048; the underside's sRGB colour; the lower span's sRGB colour). 20 B per column, 12 B per gap, plus 8 B per chunk of the far square (8.2 MiB of chunk table at far radius 512) |
| Boxes | A column is a box from y −64 up to its surface, cut into spans by its gaps since M22 task 4 (`aktis_render::lod::spans`: the preview's boxes); a wet column adds a water plane at its top, 114/1024 below the block top (the detail mesh's source height) |
| Walk (`trace_far`, CPU reference `FarField::trace`) | Clip to the far square and below the highest top; a 2D walk over groups, then chunks, then cells, skipping any group or chunk whose max top lies below the ray over it (1/1000 block slack); in a cell, for each span: the side the walk came in through if the ray is within the span there, its top from above, its underside from below (direction 0, a gap's roof colour); then the water plane from above (or from below with `both`). The max pyramid still bounds every span. A glowing column's light word applies to its own top face only. Checked against brute force on 1 200 random rays, half of them upward from inside gaps or under the terrain |
| Scene | `trace_scene` = the quad grid, then the far walk up to the near hit; every ray uses it (camera, bounces, shadow and light rays, the albedo, map and feature views, the under-water test) |
| Hits | A far hit carries a made-up quad (`Hit.fq`, `quad` = `FAR_QUAD`) with `FLAT_BIT`: no texture, its colour (sRGB rgba8) in `uv_origin`, white tint, the face direction and "shaded" in `color`; LabPBR maps give the defaults (diffuse). Water hits add `FAR_WATER_BIT` and the translucent pass: water material and absorption with the column's water tint, texel = the palette's water colour ÷ the tint (alpha 190), so the albedo view blends it like the preview |
| Albedo view | Matches the preview's far terrain: 0.04–0.05 % of pixels differ on a generated ring (`pt_gpu.rs`) |

`Test`, detail 8, far 128, low view towards the horizon at 1280×720 (release, M5 Max,
2026-12-01): 6.8 MiB on the GPU; path view 0 bounces 2.0 → 3.1 ms/spp, 2 bounces 6.5 →
12.0 ms, 5 bounces 6.8 → 12.3 ms (rays that used to leave for the sky now hit terrain and
bounce, and their shadow rays cross the heightfield); albedo pass unchanged.

### Materials (`brdf`, Working)

ADR 0010. `aktis_pt::brdf` is the CPU mirror of the material code in `trace.wgsl` (keep them
in step). Used only when the world has LabPBR maps; otherwise every surface is the M2
Lambert surface and the M2 code path runs unchanged.

| `_s` green | Material | Fresnel F | Diffuse |
|---|---|---|---|
| 0 (also the default for unmapped textures) | Lambert only | — | albedo / π |
| 1–229 | Dielectric, F0 = G/255 | Schlick | albedo / π × (1 − F(n·v)) (1 − F(n·l)) |
| 230–237 | Metal (iron, gold, aluminum, chrome, copper, lead, platinum, silver) | exact conductor Fresnel from the spec's n, k per RGB channel, × albedo | none |
| 238–255 | Metal with F0 = albedo | Schlick(albedo) | none |

| Piece | Detail |
|---|---|
| Roughness | GGX alpha = `(1 − smoothness)²`, at least `ALPHA_MIN` = 0.002 |
| Specular | GGX D × height-correlated Smith visibility × F(v·h); single scattering |
| Sampling | Specular lobe with probability Schlick-F(n·v) clamped 0.05–0.95 (dielectrics), 1 (metals), 0 (Lambert); GGX visible normals (Heitz 2018); else cosine-weighted. pdf = p·D·G1/(4 n·v) + (1 − p)·cos/π |
| Sun MIS | Power heuristic between sun-disk samples (pdf 1/Ω, Ω = 2π(1 − cos r)) and BRDF samples that escape inside the disk |
| Translucent | The pass-through branch is unchanged; the material applies on the "surface" branch |
| Overrides (M14) | A quad's material entry (see "Material overrides") replaces the fields it sets, also without maps: smoothness sets the GGX roughness; metalness gives `Reflection::Blend` (the dielectric lobe, F0 = the material's own or 0.04, mixed with a metal lobe of F0 = albedo by metalness); `ior` sets the dielectric F0 to ((n − 1)/(n + 1))². Lambert surfaces get a 0.04 dielectric lobe once a field is set |
| SSS (M14) | The `_s` blue channel 65–255 → subsurface 0–1 (see "Subsurface scattering") |
| Unused | Porosity, `_n` AO and height |

### Material overrides (`materials`, M14 task 1, Working)

ADR 0028. The scene's `[[materials]]` list (`aktis_scene::MaterialOverride`,
[scene.md](scene.md)) is resolved by the app with
`MaterialMap::resolve(&scene.materials, grid.states(), &tags)` and handed over with
`PathTracer::set_materials` (a changed map restarts accumulation).

| Piece | Detail |
|---|---|
| Resolve | Per block state the winning entry: block id > tag (`aktis_assets::BlockTags`) > group (`MaterialGroup::contains`); among equals the later wins. At most 255 entries (`MAX_MATERIALS`) |
| Table | `GpuMaterial { a: [emission, smoothness, metalness, ior], b: [refractive, subsurface, 0, 0] }`, −1 = unset, values clamped; entry 0 = none. Uniform binding 22, written when the map's generation changes |
| Per quad | `QuadGrid::infos()` keeps each quad's block, state, layer and light level; the engine writes the state's entry into the info texture (binding 21) when the materials, PBR or cell size change, never re-meshing |
| Shader | `apply_override(m, i)` after the material is built; `mat_refractive(i)`, `mat_shapes_brdf(i)` |
| Scope | Path tracer only: the preview and shader packs ignore overrides; overrides apply with PBR off too |
| Animation (M20 task 3) | The set number fields are tracks `materials.<target>.<field>` ([animation.md](animation.md#what-can-be-animated)). The app resolves the map from the scene at the playhead, and in jobs per frame: a frame whose overrides changed waits one step for the new map before it traces |

### Refractive glass (M14 task 2, Working)

| Piece | Detail |
|---|---|
| Interface | A hit on a refractive quad (`config2.y` = 1): with probability texel alpha a diffuse surface (frames stay solid); otherwise a smooth Fresnel interface like water (`fresnel_dielectric`, `ior` from the override, default 1.52), not a bounce. Clear texels of refractive quads are hit by path rays (`quad_refractive` in the alpha test), so the clear middle refracts too |
| Medium | `Medium { inside, sigma, glass }`: entering glass sets σ = −ln(tint) / `transmissivity_cap` per block (the full tint after one block at cap 1); joined glass is one volume (the ray leaves only through a face into air); panes too. Murk and fog are skipped inside glass |
| Shadow rays | Cross glass unbent with its transmittance, as through translucent blocks (the double-counting rule of "Water"); in the High sun mode water and refractive glass block sun shadow rays and refracted paths that reach the disk count it |
| Tint cap | Render › Tint cap (1–3, `MAX_TRANSMISSIVITY_CAP`): divides σ, so tinted glass lets more light through (Chunky's transmissivity cap, behaviour read only) |

Check (GPU test): a striped wall seen through a glass block shifts as Snell's law predicts.

### Subsurface scattering (M14 task 3, Working)

Thin diffuse transmission. `Shading` carries `sss` (override, else with PBR the LabPBR SSS
channel, else 0). `shading_bsdf` = (1 − sss) × BRDF on the front, `sss × albedo / π × |cos|`
behind; light samples behind the surface start their shadow rays through it
(`shadow_origin`). A bounce goes through with probability `sss` (cosine around −n_g, from
just behind the surface, pdf `sss · cos / π`), else is the front BRDF's (pdf × (1 − sss)).
No extra random numbers when `sss` = 0.

Check (GPU test): the shadow side of a lone leaf under an overhead sun is black without and
0.27 × sss² × albedo² × E / π with subsurface 0.5 (two passes through the leaf, the bottom face seeing part of the top).

### Normal mapping (`shading`, Working)

`aktis_pt::shading` is the CPU mirror of `tangent_frame` / `decode_normal` /
`shading_normal` in `trace.wgsl` (keep them in step); `Quad::tangent_frame()` gives a quad's
frame.

| Step | Detail |
|---|---|
| Tangent frame | Solve `edge_a = T·Δuv_a.x + B·Δuv_a.y`, `edge_b = T·Δuv_b.x + B·Δuv_b.y` for T = ∂P/∂u, B = ∂P/∂v; T made orthogonal to N = normalize(`edge_a × edge_b`), B = ±(N × T) on the side of ∂P/∂v (rotated and mirrored UVs keep their orientation). Degenerate UVs: any frame around N. Meshed faces: top u = +x, v = +z; north u = −x, v = −y; east u = −z, v = −y |
| Map normal | `_n` texel at the hit (level 0) → x, y = v × 2 − 1 (rescaled to the unit circle if longer), z = √(1 − x² − y²). **DirectX**: +x along T (+u), +y along B (+v, down the texture) |
| Shading normal | normalize(x·T + y·B + z·N); on a quad's back side mirrored through the surface (n − 2(n·N)N) so bumps keep their direction along it; if n · (towards viewer) < 0.01 (`MIN_VIEW_COS`) it is pushed towards the viewer until it equals 0.01 |
| Used for | Sun term (n·l, plus n_g·l > 0) and the bounce direction. Not for: ray offsets, the "above the surface" tests (n_g), the debug views, translucent pass-through decisions |
| Without maps | n = n_g; the map isn't sampled (`config.z` = 0), so vanilla worlds render exactly as before |

The `_n` AO and height channels aren't used (AO: the path tracer computes occlusion; height:
POM is out of scope for M3).

### Fog (Working)

ADR 0013 (addendum). Height fog from `scene.fog` through `aktis_render::fog::FogModel` (heights
relative to the mesh origin); `trace.wgsl` mirrors `extinction`, `optical_depth`,
`sample_distance`, `hg_phase` and HG sampling. Fog layers (M12 task 9, `scene.fog.layers`,
at most 4) add Gaussian bands of extinction `d · e^(−((y − h)/w)²)` on top: their optical
depth is closed form through erf (`fog_layer_depth`, Abramowitz & Stegun 7.1.26 erfc;
`erf_diff` keeps both tails accurate; Simpson's rule for nearly level rays). With layers,
free flight inverts the summed optical depth numerically (doubling, then 32 bisections);
without, the closed form is unchanged. Frame: `fog_color.w` = layer count, `fog_layers` =
4 × (height, thickness, density, unused), mesh-relative. Behaviour of Chunky's `FogLayer`
read; the integral is textbook.

| Piece | Detail |
|---|---|
| Free flight | Each segment in the air: `t = fog_sample_distance(y, dir.y, u)` (exact inversion of the closed-form optical depth; BIG when the ray gets through, only going up); `t` < next surface (or a miss) → scattering event. Passing segments keep their throughput (the probability is the transmittance). One random number per segment, only with fog |
| Event | throughput × fog colour; features (if first): albedo = that, normal 0; sun sample `p(cos) · E · T` (MIS against the phase density with PBR, like a surface); light sample with `sample_lights(…, fog_scatter = true)` (phase instead of BRDF); bounce: HG-sampled direction, `last_pdf` = its phase density; counts as a bounce (Russian roulette, `max_bounces`) |
| Shadow rays | × `exp(−optical depth)` on each air segment (to infinity for the sun: finite going up), so fog casts shadows and shows shafts |
| Water | No fog under water; it resumes when a path refracts out. Murky water (M13) uses the same event code with its own medium (see "Water") |
| Off | `fog.x = 0` and no layers: no extra random numbers, images unchanged |

Checks (GPU tests, Metal): a glowing wall 5.5 blocks away through black fog, `L e^(−τ)`: 1.1564
vs 1.1606; white fog lit by a point sun from the side in front of a black wall (0 bounces),
`E · p(cos θ) · T_sun · (1 − e^(−σD))`: [0.02622, 0.02128, 0.01475] vs [0.02620, 0.02127,
0.01474]. Real world (Test save, `AKTIS_TEST_FOG=0.03`: base y 63, falloff 0.05): 6.76 /
27.79 / 34.54 ms/spp at 0 / 2 / 5 bounces (11.3 without fog at 5), 17.8 with light sampling
off; noisier per sample (denoise helps). Layers: looking straight up at a 0.5 grey sky through two
black layers (8 and 20 blocks above): 0.1569 vs the CPU's `0.5 e^(−τ)` 0.1580.

### Water (`water`, Working)

ADR 0013. `aktis_pt::water` is the CPU mirror of the water code in `trace.wgsl` (keep them in
step).

| Piece | Detail |
|---|---|
| Water quads | The `block/water_still` and `block/water_flow` layers in the translucent pass (`has_water()`; found at upload, `lights.y`, `water_misc.x`), far water and the water plane. Front normals point out of the water |
| Surface | Smooth dielectric, `WATER_IOR` 1.33. `fresnel_dielectric(cos_i, η)` (exact, unpolarized; 1 beyond the critical angle); reflect with that probability, else WGSL `refract`; offsets along the facing (flat) normal. Texture unused; no η² radiance scaling |
| Waves (M13 task 1, ADR 0027) | `water_normal`: horizontal water faces (block, far and plane) take the wave normal of `waves.wgsl` (`aktis_render::water`, shared with the preview) at the hit, flipped for faces seen from below, for Fresnel, reflection and refraction; if the tilted normal would reflect into the surface or refract out of the wrong side, the flat normal is used. Still water (`waves.x` = 0) is exactly the flat surface. Time = `FrameClock::time` |
| Medium | `Medium { inside, sigma }`; σ = −ln(colour) / `water.clarity` (light takes on the colour after `clarity` blocks, default 8; M13 task 3); the colour is the quad's biome tint or, with `water_misc.w`, the custom colour; switched at refractions; throughput × `exp(−σ d)` per segment inside |
| Murk (M13 task 4) | `water.y` = scattering per block. Inside water a free-flight distance `−ln(1 − u)/murk` before the next surface gives a scattering event, handled by the fog's event code with albedo = the water colour (`exp(−σ · clarity)`) and HG g = `WATER_G` 0.7; absorption runs up to the event. Shadow rays inside water use σ + murk. Murk 0: no extra random numbers |
| Water plane (M13 task 2) | `trace_plane` in `trace_scene`: a horizontal plane at `water.z`, seen from above (from below with `both`), turned into a made-up far water quad (`FAR_WATER_BIT`, tint = `water_color`, texel `water_misc.y`), taken only when strictly nearer than the grid and far hits. Outside only (mode 2): hidden inside the grid box and over far chunks that have columns. Bottomless: a path under it never hits anything |
| Camera | `camera_medium`: trace straight up; the first water face seen from behind (before an opaque surface, skipping translucent ones) → under water. One trace per sample, only in worlds with water (or the plane) |
| Shadow rays | `transmittance(_to)(…, medium)`: water faces pass 1 − Fresnel (unbent, no caustics) and switch the medium; absorption (and murk) inside; leaving the world under water → 0 |
| Double counting | Refraction since the last bounce → the sun disk and glowing quads found by the path aren't counted (the unbent shadow rays did); reflections only → counted fully; camera paths always |
| Features | Water events are skipped; the first surface behind gives the features (tinted by the absorption) |

Checks (GPU tests, Metal; closed forms, linear radiance): floor under 2 blocks of water lit
by an overhead sun, (1 − F0)² e^(−2σd) albedo E / π: [0.1298, 0.2153, 0.3560] vs [0.1300,
0.2156, 0.3564]; a glowing wall reflected at 74°–76°, F × L: 0.4291 vs 0.4260 (F = 0.212);
an underwater camera 5.5 blocks from a glowing wall, L e^(−5.5σ): within 0.1 %. M13: a wall
behind 4 blocks of water for clarity 4 and 16 and a custom colour: within 0.1 % of the closed
form; waves break up a mirrored wall and change with the clock (still: unchanged); a sunlit
shaft through a roof hole in murky water ~14× brighter than beside it; the plane fills the
lower rows to the horizon and leaves the loaded floor alone with outside only. Real world
(Test save, radius 8): 11.30 ms/spp at 5 bounces (9.86 before water, +15 %).

### Glowing blocks as lights (`lights`, Working)

ADRs 0012 and 0029. `aktis_pt::lights` is the CPU mirror of the light sampling in
`trace.wgsl` (keep them in step).

| Piece | Detail |
|---|---|
| Emitters | Quads with an emission override (its value), else the brighter of the vertex light level ÷ 15 (lava, model `light_emission`, the block light table in `render-core.md`) and, with PBR, the texture layer's mean `_s` emission (scanned at upload, `layer_emission`; M14 task 7). Power = area × emission. `PathTracer::light_count()` (quads) |
| Light blocks | Quads grouped by block (`LightSet::build`); a block's power is its quads' sum; within a block a quad is picked by its share (cumulative table) |
| Grid (M14 task 4) | Uniform over the lights' box, cell `light_cell` blocks (8, 2–32); each cell lists the light blocks within one cell (Chebyshev) with weight power ÷ max(d², (cell/2)²) from the cell centre and an alias table; capped at 2²² cells / 2²⁴ entries (else no grid) |
| Pick | 90 % (`GRID_SHARE`) from the cell's list, 10 % from the global alias table by power; `block_pmf(b, cell)` = the combined probability, mirrored on the CPU and in WGSL. Without a grid: the global table |
| Records | One `array<vec4<u32>>`: per block (first quad, count, power, global probability) and (centre xyz, global alias); then quads (quad, share, cumulative, 0), cells (start, count, weight, 0), entries (block, probability, alias, 0) |
| Modes (task 5) | `LightMode`: None (no light samples; bounces find lights), One (one quad of one block), OneBlock (every quad of one block), All (every glowing quad). Rebuilt when materials, PBR or the cell size change |
| Strength | `scene.block_light.strength` (keyed) scales all block emission, hits and samples alike; 0 turns light sampling off |
| Point | Uniform on the parallelogram `origin + u·edge_a + v·edge_b` (triangles: half the area, points with u + v > 1 folded to (1 − u, 1 − v)); both sides emit. Density `pmf · share · d² / (area · \|cos θ_light\|)` |
| Shadow ray | `transmittance_to(p, l, d − max(10⁻³, 10⁻⁴ d))`: opaque blocks it, translucent layers attenuate (like the sun); the sampled texel must pass the alpha test |
| Emitted | albedo × emission × 4 × strength; × texel alpha for translucent quads (a translucent hit is a surface with probability alpha) |
| BRDF | Lambert `albedo / π · cos` (pdf `cos / π`) without maps; `brdf_eval` / `brdf_pdf` with maps; `shading_bsdf` with subsurface scattering |
| MIS | Power heuristic both ways; the hit side uses the pick probability from the last scattering point (`last_p`), the distance (`seg_t`, through translucent layers) and the bounce's pdf (`last_pdf`); weight 1 for the light sample at the last vertex |
| No lights | `lights.x = 0`: no extra random numbers or rays, images as before |

**Far lights** (M22 task 6, decision 12):

| Piece | Detail |
|---|---|
| Emitters | A far column whose surface block (its floor under water) glows: emission = the state's material override, else its light level ÷ 15 (`LodPalette::light`: the state's level, lava 15, or a model element's `light_emission`). Its top face (2ⁿ × 2ⁿ at level n) is the light, power = area × emission. No textures, so no map emission |
| Source | `FarField::lights` (`FarLightSource`: per column its surface state and top, plus the chunk table; ~4 B per column on the CPU) is kept by the engine; `FarLightSource::emitters` makes the glowing columns `FarEmitter`s whenever the lights rebuild (materials, PBR, cell size or a new far upload) |
| Light set | `LightSet::build_with_far`: far lights are blocks after the detail blocks, one quad each; their quad record is `(FAR_LIGHT, side, 1, column)`. They are in the global alias table and the **far grid**: 2D cells of one chunk (`FAR_CELL` 16), each listing the far lights whose cell is at most 1 cell away (Chebyshev), weighted by power ÷ max(horizontal d², 8²); same caps as the 3D grid, which keeps the detail blocks |
| Pick | `GRID_SHARE` (90 %) is split equally between the lists that cover the point (3D cell, far cell), 10 % stays global; `block_pmf` mirrors it. With one list it equals the M14 rule |
| Light words | `FarField::light_offset`: one word per column (light block + 1, 0 = none), rewritten by the engine with each light rebuild (`write_buffer`; the far buffer is `COPY_DST`). `far_cell` puts it in the hit's top-face quad (`uv_a`) |
| Hits | A far top face with a light word emits `colour × power ÷ area × 4 × strength`, MIS-weighted against the light sample like a glowing quad (`far_light_of`, `quad_emission`, `light_pdf`) |
| Samples | `far_light_quad` builds the top face from the block's centre and side; colour from the column's packed colour |
| Mode All | Loops over the near quads only (`light_layout.w`); far lights are left to bounces (their `light_pdf` is 0), so the image is still unbiased |
| Count | `light_count()` counts near quads only; the log line adds the far columns |

Checked: `far_lava_lights_the_terrain_round_it` (GPU): a roof over a detail floor inside a
ring of far lava, no sun or sky: dark without the glow; light sampling (3 bounces, 4096
spp) 0.2022 vs hit-only (4 bounces, 8192 spp) 0.2021 mean, 16-spp RMSE halved; with a
glowing block on the floor too (both grids at once) 0.2122 vs 0.2120; mode All matches.
Splitting the share wrongly in the shader fails it (0.141 vs 0.212). `Test` (detail 8, far
128): 302 of 823 488 far columns glow; light set 1 ms, light source 3.2 MiB.

**Sun sampling modes** (M14 task 6, `SunMode`, `config2.x`), for the sun and the moon:

| Mode | Behaviour |
|---|---|
| Fast (default) | As before: shadow rays only; without PBR bounces that hit the disk add nothing |
| Importance | Bounces that reach the disk count it, MIS-weighted against the sun samples, also without PBR |
| High | Like Importance, but water and refractive glass block sun shadow rays, and refracted paths that reach the disk count it fully (caustics, slow to converge) |

M14 checks (GPU tests, Metal): 64 lamps on a 32 × 32 floor, direct light only: the grid's
mean equals the global list's within 2 % and its floor RMSE at 16 spp is a third (0.11 vs
0.34); the light modes converge and strength scales the glow; the sun modes converge
without refraction and High lights the floor under glass; a level-0 lamp with an emission
map is sampled (same light, under half the noise of hit-only light) and isn't a light with
PBR off.

Checks (GPU tests, Metal): a floor 5 blocks from a glowing cube, no sun or sky, 3 bounces
with light sampling vs 4 hit-only:

| Floor / light | Mean (4096 spp vs 16384 hit-only) | RMSE at 16 spp (sampled vs hit-only) |
|---|---|---|
| Lambert / glowing cube | 0.00177 vs 0.00176 | 0.0010 vs 0.0126 |
| GGX dielectric / glowing cube | 0.00076 vs 0.00074 | 0.0005 vs 0.0045 |
| Lambert / translucent glowing cube | 0.00110 vs 0.00111 | 0.0078 vs 0.0238 |

An analytic integration of the direct light at the image centre (2.5 blocks from the light)
lies between the two estimates (light sampling +0.6 %, hit-only −0.5 %, 65 536 spp each).

### Sky and sun (`aktis_render::sky`, Working)

`SkyModel::new(&scene)` (or `with_cache`, reusing a `NishitaCache`) computes per-frame
constants on the CPU; the shader evaluates the same sky per direction.
`SkyModel::radiance(dir)` is the CPU mirror (tests compare them). `sky.model` picks the sky
(ADR 0026): Preetham (files from before M12), Nishita (new projects, "Physical" in the UI),
an HDRI, a skybox, or a solid colour or gradient ("Colour", "Gradient").

| Piece | Detail |
|---|---|
| Preetham | Preetham et al. 1999: Perez distribution `(1 + A e^(B/cos θ)) (1 + C e^(Dγ) + E cos²γ)` for luminance Y and chromaticity x, y; coefficients and zenith values from `sky.turbidity` (clamped 1.7–10) and the sun's zenith angle; xyY → XYZ → linear sRGB. Directions below the horizon take the horizon's colour in the same compass direction |
| Units | Zenith luminance (kcd/m²) × 1000 × π / 100 000: 100 000 lux of sunlight ↔ irradiance π. × `sky.intensity` (`sky_scale.x`, applied when sampling) |
| Nishita (M12 task 1) | `sky::nishita`: single scattering along the view ray (48 steps) with the sunlight's transmittance from each step (8 steps; none in the planet's shadow), over a 6360 km planet with a 60 km atmosphere, viewer 10 m up. Rayleigh β = (5.80, 13.56, 33.1)·10⁻⁶/m at 680/550/440 nm, scale height 8 km; Mie β = 4·10⁻⁶ × (turbidity − 1)/m, albedo 0.9, scale height 1.2 km, Cornette–Shanks g = 0.76; ozone absorption (0.65, 1.88, 0.085)·10⁻⁶/m in a tent peaking at 25 km (±15 km). Solar irradiance above the atmosphere is set so an overhead turbidity-3 sun gives `SUN_IRRADIANCE` (green). Baked in `f64` to `NishitaLut` (256 × 128: columns = √(elevation/90°), rows = azimuth from the sun 0–180°, texel centres at the ends) when the altitude or haze changes; uploaded as `Rgba16Float` to binding 16; `nishita_uv` (mirror of `lut_coords`, azimuth by `atan2`) + hardware bilinear filtering. Below the horizon: the horizon's texel at that azimuth. Formulas from Nishita et al. 1993 and Bruneton's coefficients; Chunky's `NishitaSky` read for behaviour only |
| Solid, gradient (M12 task 4) | `sky::env::EnvMap`: a world equirectangular map of linear radiance. Solid: 1×1. Gradient: 1 × 256 rows, each `gradient_color` at its centre's elevation (linear between the stops around it, the end stops' colours beyond them). Built by `SkyCache` only when the colours change; uploaded to binding 16 (`sky_mode.x` = 2), sampled at `equirect_uv(dir)` (mirror: `EnvMap::sample`, bilinear, repeat round the horizon) × sky intensity. Haze doesn't change them; the sun keeps the Preetham sun's colour and lights as before |
| Image sky (M12 task 2) | `sky.map` loaded by the app (`env::load_map`: HDR/EXR linear, PNG sRGB → linear; equirectangular kept, at most 8192 wide; angular maps resampled to an equirectangular map twice the disc's size; `angular_uv`: centre north, east right, rim south) and handed over with `set_sky_image`; uploaded like the other maps (box-filtered to the device's texture limit). The map stays in its own frame; `frame.sky_rot` (rows of `env::map_rotation`: world → map, the inverse of yaw clockwise, pitch up, roll about the centre, then mirrored) turns lookups into it. Until the image loads the Preetham sky renders. The scene's sun still lights (an HDRI with a sun in it usually wants Sun › Intensity 0) |
| Skybox (M12 task 3) | Six faces (`env::load_skybox` / `from_faces`: square, equal sizes) resampled on load to an equirectangular map 4 × the face size wide (at most 8192), each texel from the face its direction falls on (`skybox_uv`: largest axis; per-face forward/right/up seen from inside, bilinear, clamped at face edges). From then on it is an image sky: same rotation, importance sampling and preview |
| Image sky light | Importance sampling (`sky_mode.z` = 1): `EnvCdf` (CPU, on at most 512 columns) picks a texel with probability ∝ luminance × sin θ, each texel weighted by its brightest 3×3 neighbour (the map is filtered bilinearly, so a bright texel spills half a texel; without the dilation those spills gave fireflies); uploaded to binding 18 (`R32Float`, w × (h + 1): row CDFs, then the marginal CDF). At each surface and fog event one direction from `sample_env` (binary searches, jitter inside the texel; density p × w·h / (2π² sin θ)) with a shadow ray, MIS (power heuristic) against the BRDF or phase density; bounces that reach the sky are weighted by `env_pdf` the other way (after water: reflected 1, refracted 0, as for the sun disk); full weight at the last vertex. Without PBR the BRDF density is cos/π. Same image as without it (MIS), much less noise: 16× lower RMS error at 16 spp for a small bright spot in the GPU test |
| Sun colour | Preetham: transmittance `exp(−(τ_Rayleigh + τ_aerosol) · air mass)` per channel at 680/550/450 nm; Rayleigh after Hansen & Travis, aerosols by Ångström (α = 1.3, β from turbidity, Preetham), Kasten–Young air mass. Normalized so an overhead sun through a turbidity-3 sky gives `SUN_IRRADIANCE` = π (green). × `sun.intensity` |
| Sun disk | Radiance = irradiance / disk solid angle `2π(1 − cos r)`; none for `angular_diameter` 0 |
| Sun colour (Nishita) | The sun's own transmittance through the same atmosphere (64 steps), 0 once the ray meets the ground; × the same solar irradiance, so an overhead turbidity-3 sun is π |
| Night | Preetham: sun below the horizon: no sunlight; sky colours of a sun on the horizon, fading (quadratically) to black at −6°. Nishita: real twilight (an upper-atmosphere glow; at −10° under 0.1 % of noon overhead, under 0.5 % on the horizon below the sun) |
| Clouds (M12 task 8) | `aktis_render::sky::clouds::CloudLayer` (placement, CPU mirror of the march) and `cloud_march` in the shader. The pack's `clouds.png` (`aktis_assets::CloudMap`, set with `set_cloud_map`, bound at 20) laid flat and repeating: each cloud texel a box `clouds.size` (12) blocks square and a third as high, bottoms at `clouds.height`, offset by `clouds.offset_x/z`, only columns whose centre is within 2048 blocks (horizontally) of the camera. A ray clips to the slab, then walks the columns it crosses (2D DDA, at most 512) and enters a box going from a clear column, or from outside the slab, into a cloudy one. Path rays stop at an entered box with probability 0.8 (`CLOUD_ALPHA`; else pass through it) when it is nearer than the next surface (fog may scatter first): a white Lambert surface (albedo 0.9) with the sun, image-sky and glowing-quad samples and MIS a surface gets, then a cosine bounce; the denoiser features record it. Shadow rays that leave the world multiply 0.2 per box entered (`cloud_transmittance`, the expected value), so clouds shade the ground. No rays are spent and no random numbers drawn with clouds off (images unchanged). Behaviour of Chunky's `Clouds`/`CloudMaterial` read; the DDA is a textbook grid walk |
| Night lighting (M12 task 10) | `sky::moon`. Once the sun is at or below the horizon the directional light (`frame.light`, `sun_light`, `sun_disk`; `SkyModel::light_dir`, `light_irradiance`) is the **moon**, opposite the sun, same angular size: irradiance `π × sun.intensity / 400 × night.moon × lit fraction ((1 + cos(phase·45°))/2) × fade` (smoothstep from the sun at 0° to −6°), so shadow rays and MIS work as for the sun. Phase: `Scene::moon_phase` (`night.phase`, or from the date with a sun from time). Seen directly (bounce 0): `moon_seen` draws the phase's texture (binding 19, `Rgba8UnormSrgb`, nearest texel, premultiplied by alpha) as a square sprite facing the viewer, top towards the zenith, each white texel at a full moon's light ÷ the disc's solid angle × the sun's seen multiplier (0 with the disc hidden); bounces see the uniform disk. Textures from the asset stack (`aktis_assets::MoonPhases`, set with `set_moon_phases`); without them a drawn grey moon (`moon::drawn_moon`). Preetham and Nishita also get a faint blue **night glow** (`NIGHT_GLOW` × `night.moon` × the same fade, before the sky intensity; about a tenth of a full moon's light on the ground) and **stars** (`stars_seen`, bounce 0 only): a 3D grid of 300 cells per unit cut by the sphere, 0.4 % of cells holding a round star (radius 0.18 cell, in the cell's middle 60 %) of hashed brightness³ × 0.03 and a slight orange-to-blue tint, fading towards the horizon, fixed to the world; × `night.stars` × a smoothstep from the sun at −6° to −12° × the sky's seen multiplier. Colour and image skies get neither (the moon still lights them). Artistic values (the real moon is ~1/400 000 of the sun) |

**Albedo view** (debug): one ray per pixel centre, front faces only
(like the preview's culling), colour = texture × tint × the preview's face lighting (fixed
face brightness × (0.6 + 0.4 × sun diffuse), emission floor), translucent layers blended front
to back (up to 8) over the first opaque/cutout hit, preview sky colour behind. It exists to
check geometry against the preview; the GPU tests require the two to match pixel for pixel on
handmade blocks.

**Normal map / Specular map views** (debug, one pass): one ray per pixel centre, front faces
only, the first accepted surface (translucent ones included); the output is the stored LabPBR
texel's RGB **as data** (no sRGB encoding), so the image's bytes are the map's bytes: normal
x, y, AO / smoothness, F0 or metal, porosity or SSS. Surfaces without maps show the defaults
((128, 128, 255) and black); nothing hit is black. How the path view uses the maps: see
"Normal mapping" and "Materials" above.

### Denoiser features (Working)

The auxiliary images Intel Open Image Denoise takes besides the colour (its `albedo` and
`normal` inputs), following its documentation's advice. Every path-view pass (and every pass
of the AOV views) adds one sample per pixel, from the same jittered camera ray as the colour,
so they share its pixel filter.

| Feature | Per sample |
|---|---|
| Recorded at | The first surface the path scatters at. A translucent layer the path passes through isn't one (its colour tints the albedo, as it tints the light behind it); one it stops at is. Where the path reaches the sky first: albedo = that tint (1 without glass), normal = 0 |
| Albedo | Reflectance at normal incidence: the diffuse colour (texture × tint; also for dielectrics and albedo metals), for the LabPBR metals 230–237 the conductor Fresnel at 0° × albedo. × pass-through tint, clamped to 0–1. With PBR off: texture × tint |
| Normal | The shading normal (normal map applied when PBR is on), world space, facing the viewer |
| Buffer | `features[2i]` = (albedo sum, sample count), `features[2i + 1]` = (normal sum, coverage sum: the transparent background's alpha, M12); written over on the first pass after a reset |
| Readback | `read_features` → `Features` with the means (normals are means of unit vectors: length ≤ 1, as OIDN expects); `None` before the first pass or after a reset |
| Depth (M20 task 5) | Only with `set_depth_feature(true)` in the path view (`frame.passes.w` = 1; a change recreates the target and restarts): binding 25 sums `path_depth` (the distance from the camera ray's origin to the first scattering point: surface, cloud or fog event, as the passes' depth) and the hit count per pixel. `read_depth` → mean depth per pixel, `passes::NO_DEPTH` where fewer than half the pixel's samples hit (sample count from the albedo's w); `None` when off. Not in dumps: `load_accumulation` clears it, so it counts only later passes. For temporal denoising |

Views: **Albedo AOV** (mean albedo, sRGB-encoded) and **Normal AOV** (mean normal as
`n × 0.5 + 0.5`, data, not sRGB), progressive up to `target_spp`. They run the path only to
its first surface (`path_radiance(…, features_only = true)`), with the same random numbers as
the path view up to there, so their features equal the path view's for the same passes.

### Denoiser (`denoise`, Working)

ADR 0011, ADR 0024. Intel Open Image Denoise behind the Cargo feature `denoise`, **on by
default**. `build.rs` downloads the pinned official package into `.oidn/auto` on the first
build (the folder `.cargo/config.toml` gives the `oidn` crate as `OIDN_DIR`). It adds an
rpath on macOS/Linux and copies the DLLs next to the binaries on Windows. Releases ship the
library next to `aktis`. `--no-default-features` leaves it out. `aktis_pt::denoise`:

| Item | Detail |
|---|---|
| `AVAILABLE` | Whether this build has OIDN |
| `OIDN_VERSION` | The pinned OIDN release (2.5.1, `build.rs` and `scripts/fetch-oidn.sh`) |
| `probe()` | Creates a CPU device and denoises an 8×8 flat image (loads the device module and weights); `Ok(DenoiserInfo { device: "CPU" })`, `Err(NotBuilt)` without the feature, `Err(Oidn(..))` for a broken install. The app calls it at start-up on a worker thread and logs the result |
| `denoise(&DenoiseInput)` | Runs OIDN's `RT` filter on the calling thread (new CPU device each call): HDR colour + albedo + normal → `DenoisedImage { size, color, stamp, elapsed }`; non-finite outputs → 0, negatives clamped. `NotBuilt` without the feature, `Size` if the three images don't have one value per pixel |
| `Denoiser` | Worker thread that keeps one CPU device: `submit(input)`, `try_recv()` / `recv_timeout()`. Queued inputs behind a newer one are skipped, so it always works on the newest image. Dropping it ends the thread after the current image |
| `Stamp { accumulation, samples }` | Which accumulation, at how many passes, an image belongs to. `PathTracer::stamp()`; the accumulation counter goes up on every restart (reset, new world, new size) |

Engine side (`PathTracer`):

| Call | What it does |
|---|---|
| `denoise_input(gpu)` | Path view only, after the first pass: reads the accumulation (mean colour, linear radiance before exposure) and the features back → `DenoiseInput` with the current stamp. Blocks (6.5 ms at 1280×720 once the GPU is idle) |
| `show_denoised(gpu, &image, look)` | If the image's stamp and size match the current accumulation: uploads it (`vec4<f32>` per pixel, a = 1, buffer created on first use) and runs the display pass into the output texture; returns `false` (and changes nothing) for a stale image. `showing_denoised()` is true until the next pass or `show_raw` |
| `show_raw(gpu, look)` | Runs the display pass over the accumulation: the raw image again (or with a new exposure or tonemapper) without tracing; `apply_post` calls it (or `show_denoised` with the last image) when the look changed |
| Passes (M15) | `DenoiseInput::passes` holds the pass layers' means (`Passes`) when the engine has them, and `color` is then the light groups mixed as shown; `pass_layers(scale)` gives the EXR layers. `Stamp::mix` identifies the mix (0 without passes or with all weights 1), so a denoised image of another mix is stale; `apply_post` shows the raw image after a remix until the denoiser has the new one. The denoised buffer is one layer (the mixed image) |
| Radiance for export (M15) | `DenoiseInput::hdr(scale)` / `DenoisedImage::hdr(scale, &raw)` → `HdrImage` (mean × 2^EV, premultiplied, alpha = mean coverage; the denoised one takes the raw alpha): what EXR and 16-bit PNG save, exactly the accumulation mean |
| Display pass | `shaders/display.wgsl`, its own pipeline and bind group (uniform, the image buffer, the output texture, the feature buffer; so `trace.wgsl` keeps its storage-buffer count): rgb / a × 2^EV → tonemapper (`size.w`) → sRGB, the path view's colour pipeline (ADR 0008; keep in step). With the last pass's `sky.transparent` (`size.z` = 1) the alpha is the raw mean coverage from the features and the colour (premultiplied, also when denoised: OIDN gets the premultiplied colour) is un-premultiplied first, so the denoiser keeps the alpha |

Auxiliary images: the accumulated albedo and normal means, passed as they are (OIDN's mode
for aux images that may hold some noise: `cleanAux` off, no prefiltering; maintainer,
2026-11-28). The `oidn` crate 2.5.1 can't prefilter aux images (its `RT` filter always sets
a colour input) and its `clean_aux()` sets a parameter OIDN doesn't know (`clean_aux`
instead of `cleanAux`), so we don't call it.

Quality and speed (Metal, M5 Max): on the GPU test scene (floor, stone blocks, blue glass,
96×96, −2 EV) the display-space RMSE against a 4096 spp reference drops from 0.0223 (4 spp)
to 0.0071 denoised, between raw 16 spp (0.0115) and 64 spp (0.0058). At 1280×720 (benchmark
world, 16 spp): readback 6.5 ms, OIDN 146 ms on the CPU (172 ms for the first call, which
creates the device and loads the weights), upload + display 3–4 ms.

Not done (and why): following delta paths through mirrors or glass to the first rough
surface (OIDN's alternative; smooth surfaces here still have `ALPHA_MIN` roughness, and glass
doesn't refract yet); prefiltered aux images with `cleanAux` (not possible with the `oidn`
crate's safe API, see above); GPU devices (CPU only in M4, ADR 0011).

### Temporal denoising (`temporal`, M20 task 5, ADR 0045, Working)

`TemporalDenoiser` blends each frame of an animation with the previous blended one, after
OIDN, so the denoiser's blotches stop shimmering. The render jobs drive it (app.md →
"Render jobs"); it takes CPU images and runs one compute pass (`shaders/temporal.wgsl`).

| Piece | Detail |
|---|---|
| Input | `TemporalFrame { size, color, albedo, normal, depth, camera }`: the denoised RGBA (jobs pass the premultiplied radiance × 2^EV), the features' means, `read_depth` and the frame's `Camera` |
| `blend(gpu, &frame)` | Uploads the colour and a guide (two `vec4`s per pixel: albedo + depth, normal), dispatches 8 × 8 groups, reads the result back; the result and guide become the history (kept on the GPU) with the camera. Without a history, at another size, or when either camera isn't perspective or orthographic: the colour comes back unchanged. `reset()` drops the history |
| Reprojection | Positions relative to the current eye's block (precision far from the origin). The pixel centre's pinhole ray from the current camera's inverse view-projection (two depths), × the depth (from the eye, or the camera's plane when orthographic); projected with the previous view-projection. Sky (`NO_DEPTH`): the direction alone (`w` = 0), or the same pixel when either camera is orthographic. Behind the camera or off the image: rejected |
| Tests | At the nearest previous pixel: depth within `DEPTH_TOLERANCE` (5 %) of the expected one (distance from the previous eye, or along its forward when orthographic) + 0.05 blocks; normals' cosine ≥ `NORMAL_COSINE` (0.9; both or neither zero); albedo within `ALBEDO_TOLERANCE` (0.3) per channel; sky only matches sky |
| Blend | The history sampled bilinearly, clamped per channel to the current 3 × 3 min/max, then `mix(history, current, ALPHA)` with α = 0.2. Rejected pixels: the current colour |
| Checked | Unit tests (`temporal.rs`: no history across fisheye, positions near the eye, a still camera maps pixels to themselves, uniform size, guide packing); GPU (`tests/temporal_gpu.rs`): a still camera blends with the unclamped history and clamps a flat frame, another albedo, normal, depth or the sky rejects, an orthographic pan reprojects a ramp exactly, a perspective turn moves the sky's history; `pt_gpu.rs` `the_depth_feature_holds_the_first_hits_distance`; the job test in app.md |

Measured (Metal, M5 Max): a slow pan over a handmade textured floor at 64 × 48, 2 spp,
denoised: the mean frame-to-frame difference falls from 7.9 to 2.5 per 8-bit channel. With
an albedo tolerance of 0.1 it fell only to 5.9: at 2 spp a textured pixel's mean albedo
changes by more than that between frames. A 5 × 5 or 7 × 7 neighbourhood or no clamp at all
changed little.

### Performance

Generated world (`tests/pt_bench.rs`: radius 8, hills, caves, trees and translucent ice;
1.22 M quads), Apple M5 Max (Metal), release build, 1280×720:

| Step | Result |
|---|---|
| Quad grid | 82 MiB (1.67 M occupied cells, 2.44 M list entries, 16.6 k of 24.5 k bricks filled); built in 33 ms, uploaded in 8 ms |
| Albedo view | 0.9–1.5 ms per pass |
| Path view | 1.5–1.7 ms/spp (0 bounces), 5.7–7.2 ms/spp (2), 5.9–7.4 ms/spp (5) |

So 256 spp take ~2 s of GPU time at 1280×720. Until M15 the app added one sample per frame,
so on a 60 Hz display 256 spp took ~4.3 s; with the frame budget (below) the viewport traces
as many passes per frame as fit in 12 ms.

### Render passes and light groups (`passes`, M15 tasks 3–4, M21 task 10, Working)

With `PathTracerSettings::passes` (Render › Passes) in the path view, the accumulation holds
`PASS_LAYERS` = 5 `vec4<f32>` per pixel (ADR 0031); changing it restarts the accumulation.

| Layer | rgb | w |
|---|---|---|
| 0 beauty | radiance sum (as without passes) | sample count |
| 1 sun | sun and moon light: shadow rays (surfaces, clouds, fog), the disk or moon seen, MIS-weighted disk hits | depth sum over the samples that hit |
| 2 sky | sky light: image-sky samples, misses (also the stars and the night glow) | samples that hit |
| 3 block | glowing blocks: light samples and emission hits | 0 |
| 4 emission | emission hits before the first bounce (a part of block) | 0 |

| Piece | Detail |
|---|---|
| Shader | Every `radiance +=` in `path_radiance` goes through `to_sun`, `to_sky`, `to_block` or `to_block_seen`, which add to private group sums; a miss splits the disk/moon (sun) from the sky. New radiance terms must do the same, or the groups stop adding up. Each group is cleaned like the radiance (NaN dropped, clamped to 10⁶); a sample whose radiance is NaN drops its groups too |
| Depth | `distance(camera ray origin, first scattering point)` (surface, cloud or fog event: where the features are recorded); `Passes::depth` = sum / hits, `NO_DEPTH` (1e10) where no sample hit |
| Mix | `frame.passes` (x = layers, y = mixing) and `frame.mix` (four weights: sun, sky, block, emission; `Show::weights`): with any light-group weight ≠ 1, or a pass shown, the trace and display passes show Σ weight × layer / count, else the beauty layer, so at weight 1 the image is the passes-off image bit for bit |
| Show | `PathTracerSettings::show` (M21 task 10): `Show::Image` (the mix) or `Sun`, `Sky`, `Block`, `Emission`, one layer at weight 1, through the scene's exposure and tonemapper. Changing it only redraws (`apply_post` compares it with the Show last drawn, `drawn_show`); it is part of `Stamp::mix`, so a denoised image of another pass is stale; `denoise_input` returns the shown colour (`Accumulation::denoise_input_shown`). Render jobs set it to `Image` and put it back afterwards |
| CPU | `aktis_pt::passes`: `Passes::from_sums`, `mixed(weights)`, `shown(show, groups)`, `exr_layers(scale, features)` (`sun`, `sky`, `block`, `emission` RGB × 2^EV, `albedo` RGB, `normal` XYZ, `depth` Z; unmixed), `mix` (one pixel), `exr_refs` |
| Memory | 80 B per pixel instead of 16 (166 MiB at 1920×1080, 663 MiB at 3840×2160); `DeviceLimit` past the storage-buffer limit. Speed with passes on not measured yet |

### Render dumps (`dump`, M15 task 6, Working)

A dump is the accumulation of one frame on disk (format: `scene.md` → "Render dumps"; ADR
0032), so a render can stop and go on later or be split across machines.

| Piece | Detail |
|---|---|
| Read | `PathTracer::read_accumulation()`: the raw sums of every layer and the feature sums, with size, layers and samples (`dump::Accumulation`); `denoise_input` uses it too |
| Load | `load_accumulation(acc)`: refused unless the path view is shown and the layers match `wanted_layers` and the sums fit the size; restarts, writes both buffers (now `COPY_DST`), clears the depth feature (M20; dumps don't hold it), sets the sample count and shows it. Tracing goes on from there |
| Seed offset | `set_seed_offset(n)`: the shader seeds sample `i` as `n + i` (`frame.passes.z`), so renders with offsets 0 and 512 trace different samples. A dump's `ranges` record which ones; resuming sets the offset to the range's start |
| File | `Dump{hash, frame, ranges, project, accumulation}`: `encode`/`decode` (with or without the sums), `write` (to `.part`, then renamed), `read`. zstd level 3 (size not measured yet) |
| Merge | `Dump::merge`: sums add, sample counts add; refused for another hash, frame, size or layer count, or overlapping ranges (`DumpError::Mismatch`, `Overlap`) |
| Result | Resuming a dump gives sums bit-identical to the straight render; two dumps at offsets 0 and 8 merge to within 1e-4 of 16 straight samples (`pt_gpu.rs`) |

### Adaptive sampling (`adaptive`, M15 task 7, Working)

With `PathTracerSettings::adaptive` the accumulation gets one more `vec4` per pixel, last,
whose `x` sums the squared luminance; changing it restarts.

| Piece | Detail |
|---|---|
| Test | `adaptive_done` (shader) and `adaptive::converged` (CPU): a pixel with n ≥ 16 samples stops when the standard error of its mean luminance is below `noise` × max(mean, 0.01 / 2^EV). The floor lets dark pixels stop at a small absolute error |
| Skip | A stopped pixel traces nothing; its sums stay, so the display is unchanged. The threshold is `frame.config3.z` (0 = off) |
| Count | Every 16 passes the engine copies the accumulation to a buffer that is mapped without waiting and counted on a worker thread (`start_count`, `collect_count`; M21 task 11), so the count (`Progress::converged`) lags a pass or two and the viewport doesn't hitch. One count is in flight at a time; a restart drops it. A loaded dump is counted at once; the render is done when every pixel stopped or spp is reached. `spp` is the most a pixel gets |
| Result | The generated test scene, max 1024 spp, noise 0.02: average 76 spp; 98th-percentile pixel error 0.070 against 0.090 for a uniform render of the same total samples (`pt_gpu.rs`) |

### Tiled rendering (`tiles`, M15 task 9, Working)

Images past the GPU's texture or storage-buffer limits render in tiles (ADR 0033); the app's
job runner drives it (`app.md` → "Render queue").

| Piece | Detail |
|---|---|
| Limit | `PathTracer::tile_limit(gpu)`: `Limit { side, pixels }` from `max_texture_dimension_2d` and the smaller of `max_storage_buffer_binding_size` and `max_buffer_size` ÷ the bytes per pixel (16 × layers, at least the features' 32). `set_max_tile_side` caps it for tests |
| Plan | `TilePlan::new(image, limit, margin)`: one tile when the image fits; else equal tiles, sides at most `MAX_TILE_SIDE` (4096) and the limit, rows from the top. Each `Tile` has a `core` (its pixels) and a `render` rectangle (the core grown by the margin, clipped to the image). The margin (`DENOISE_MARGIN`, 64, when denoised) shrinks to a quarter of the tile side |
| Engine | `set_tile(Some(tile))`: the output texture and accumulation cover `render`; the frame's `tile` uniform holds its origin and the whole image size. The shader's camera (`image_window`, `wide_dir`, `ods_ray`, mip footprint) uses the whole image, and pixel seeds use whole-image indices, so a tile traces exactly the untiled render's samples. `FrameInput::resolution` stays the whole image |
| Dumps | `read_accumulation` records the `Placement` (tile and image size); `load_accumulation` takes only the dump of the tile being rendered. Format version 2 (`scene.md` → "Render dumps") |
| Assembly | `Assembly::paste(tile, raw, denoised, passes)` copies each image's core into the whole image (pass layers too); tiles not pasted are transparent. Since M22 task 7 only JPEG frames use it; PNG and EXR frames stream tile by tile (`app.md` → "Render queue", ADR 0050) |
| Result | 40×30 in 2×2 tiles with a 4 px margin, passes on: beauty and every pass bit-identical to the untiled render (`pt_gpu.rs`) |

### Frame budget (`timer`, M15 task 8, Working)

| Piece | Detail |
|---|---|
| Budget | `set_frame_budget(Some(d))`: passes are split into bands of at most `BUDGET_PIXELS_PER_BAND` (65 536) pixels instead of `MAX_PIXELS_PER_DISPATCH`, and `render` traces `bands_per_frame()` bands per call. The next call goes on from the band where the last one stopped (`next_band`), so a slow pass spans several frames (ADR 0056). Each pass has its own frame uniform (sample index `samples + p`), so the image is bit-identical to one pass per call. A call's bands of one pass go in one submission. `Progress::samples` counts whole passes. The app sets 12 ms (`VIEWPORT_PASS_BUDGET`) for the viewport; render jobs set `None` (one whole pass per call, one submission per band, as before). Setting or clearing the budget part-way through a pass restarts the image (the bands change). No setting |
| Busy | Under a budget, `render` traces nothing while the last call's work is still on the GPU: a flag set after the submissions is cleared by `on_submitted_work_done` (checked with a non-blocking poll). So the queue holds about one budget of path tracing, and Pause or a camera move takes effect on the next frame (ADR 0056) |
| Measuring | `PassTimer` times one batch at a time: wall time from its first submission to the queue's work-done callback (which also counts work queued before it). With `TIMESTAMP_QUERY` (requested by the app when the adapter has it) timestamps on the first band's start and the last band's end are used instead when plausible (end after start, at most the wall time); after `MAX_BAD_READINGS` (3) bad readings in a row they're dropped. Metal on Apple Silicon gave `[0, 0]` and ends before starts (2026-12-04), so it uses wall time. `pass_time()`, `has_gpu_timer()` |
| Next count | `next_pass_count(budget, batch, units, current, max)` in bands: as many as fit at the measured time per band, at least 1, at most twice the current count (ramps up smoothly; drops at once) and `MAX_PASSES_PER_FRAME` (64) passes' worth of bands. `pass_time()` = time per band × bands per pass |
| Result | The generated test scene at 64 × 36: 48 passes in 6 calls (32 per call, ~133 µs per pass; M5 Max). 256 × 600 (3 bands) under a 1 ns budget: one band per call, bit-identical to whole passes, stopping at a sample limit of 2 and going on to the target once lifted (`pt_gpu.rs`) |


Real world (`tests/pt_real.rs`, 2026-11-28): the 26.3 test save, radius 8 around spawn,
overview camera, same machine and size. With the LabPBR pack Roundista 128x R32 (128 px,
maps for 762 of the 1 265 block textures the jar's models use; 131 of 178 layers in this
area):

| | Vanilla | With the pack, PBR on | PBR off |
|---|---|---|---|
| Quads | 1.38 M | 1.39 M | |
| Textures | 176 layers × 16 px, 0.2 MiB | 178 × 128 px, 44.5 MiB with both maps | |
| Path-tracer GPU memory | 90.4 MiB | 135.2 MiB | |
| Albedo view | 4.7 ms per pass (incl. readback) | 2.2 ms | |
| Path view, 0 / 2 / 5 bounces | 1.70 / 6.75 / 6.97 ms/spp | 1.85 / 7.06 / 7.39 ms/spp | 1.74 / 6.81 / 7.19 ms/spp |

With M4's light sampling (2026-11-28, same machine, radius 8, vanilla, overview camera):
Test save 10 753 glowing quads, 9.65 ms/spp at 5 bounces (7.30 with light sampling off);
Test2 save 7 421, 13.02 ms/spp (9.72 off).

With sloped fluids (M4 task 7) the Test save has 12 382 split quads (1.394 M quads, 91.4 MiB,
13 093 lights since lava faces split too): 9.86 ms/spp at 5 bounces; the preview/albedo-view
difference stays at 1.95 % of pixels.

**End of M4** (`pt_real.rs`, 2026-11-28, Apple M5 Max, Metal, release, 1280×720, radius 8,
overview camera; includes light sampling, sloped refracting water, entities and the features
buffer; built with `denoise`):

| | Test | Test2 | Test + Roundista 128x (PBR on / off) | Test, fog 0.03 at y 63 |
|---|---|---|---|---|
| Quads (entity quads) | 1.394 M (42) | 1.405 M (0) | 1.402 M (42) | 1.394 M |
| Texture array | 180 × 64 px, 3.7 MiB | 108 × 16 px, 0.1 MiB | 182 × 128 px, 45.5 MiB with maps | 3.7 MiB |
| Path-tracer GPU memory | 95.0 MiB | 91.8 MiB | 137.2 MiB | 95.0 MiB |
| Glowing quads (lights) | 13 093 | 8 637 | 13 093 | 13 093 |
| Path view 0 / 2 / 5 bounces | 2.72 / 11.23 / 11.29–11.63 ms/spp | 3.40 / 12.49 / 13.76–13.91 | 2.76 / 11.36 / 11.82 (off: 11.22) | 6.81 / 27.97 / 34.52 |
| 5 bounces, light sampling off | 9.05–9.24 | 10.42–10.68 | 9.09 | 17.37 |
| Denoise (64 spp): readback + OIDN (CPU) | 9.6 + 170 ms | 6.4 + 171 ms | 6.4 + 169 ms | 5.6 + 171 ms |

So a clean 1280×720 image takes about 64 × 11.5 ms + 0.18 s ≈ 0.9 s on this machine (fog: ≈
2.4 s); since M3 (6.97 ms/spp) the extra cost comes from light sampling (+25–33 %) and water
(+15 %). The preview/albedo-view difference stays at 1.5–2.0 % of pixels (texture
filtering).

PBR costs ~3–6 % per sample here (two more texture reads per hit and the GGX lobe); 128 px
textures cost ~3 % on top (cache). All of the pack's 1 266-layer array (every block texture
the jar's models use) takes 316.5 MiB with both maps at 128 px; at the 256 px cap it is the
same (the pack is 128 px). Preview/albedo-view difference: 1.8 % of pixels (vanilla 1.9 %).

To look at the result: add `AKTIS_TEST_PNG_DIR=<folder>` to the benchmark command; it saves
`pt_bench_256spp.png` (images aren't committed).

### Rendering

| Piece | Notes |
|---|---|
| Traversal | Done (see Engine). No hardware RT required (ADR 0001). |
| Integrator | Done for sun, sky and glowing quads (see Path view and "Glowing blocks as lights"). |
| Materials | M2: vanilla albedo, cutout, translucent pass-through, emission (see Path view). LabPBR: debug views (task 6), normal maps (task 7), GGX specular with dielectric F0, the spec's metals and albedo metals, sun MIS (task 8, ADR 0010), emission maps (task 9). |
| Sky | Done: Preetham, Nishita, HDRI and skybox (importance-sampled), solid and gradient (see Sky and sun). HDR skymaps: M12 task 2. |
| Accumulation | Done (ADR 0008): linear `f32` storage buffer, tonemapped in the same pass. |
| Denoise | Done: features, OIDN on the CPU, display pass (see "Denoiser"); app controls in `app.md`. |
| Shaders | WGSL in `crates/aktis-pt/shaders/`. |

## Open questions

- Props (M17 task 4) get no material overrides and aren't light sources; more than 64 props
  are ignored. (Default: accept.)
- The debug views (albedo, maps) stay pinhole. Aperture shapes can't be turned; a mask
  is 256² texels, so very large bokeh shows its texel steps faintly. (Default: accept.)

- Translucent blocks other than water treat alpha as "fraction that scatters diffusely" and
  filter the rest by their colour unless an override makes them refractive (M14; new
  projects make all glass refractive, old files keep pass-through glass).
- Fog is expensive where thick (≈ 3× per sample on the test save at density 0.03): every
  scattering event pays a sun and a light shadow ray. (Default: accept; a cheaper light
  choice in fog later if needed.) The preview's fog is a plain fade, not lit.
- Water: caustics only in the High sun mode (slow to converge; no photon pass); waves tilt
  only the normal (the surface stays flat, so wave silhouettes and wave shadows don't show); the
  vanilla texture is ignored; fog layers don't scatter under water. (Decided M13.)
- With the block light table, a block's whole model glows (a torch's stick too) unless a
  LabPBR map says otherwise. (Decided M4.)
- Every vertex pays a light shadow ray even where lights contribute little (+33 % per
  sample on the real test saves). (Decided M14.)
- Far lights are coarse: at level n a glowing column's whole 2ⁿ × 2ⁿ top glows (the top is
  the highest block of the cell), side faces of far boxes don't emit, and far glow under
  water passes the water plane like other light. A material override that makes a common
  block glow turns every such far column into a light. (Decided M22 task 6.)
- Across the whole light-sampling test image, light sampling comes out ~0.4 % brighter than
  hit-only at 2.5 blocks from the light, a little more than hit-only's estimated noise;
  against an analytic value at the centre both are within 0.6 %. (Default: accept; look again
  if a scene shows a visible difference.)
- Adaptive sampling's mean error is not lower than a uniform render at equal samples; the
  worst pixels are. Its count lags a pass or two (M21 task 11), so a render can trace a few
  passes past the point every pixel stopped; those passes skip every pixel. (Default:
  accept.)
- Tiles render one after the other, so adaptive sampling's "% done" and the progress are
  per tile, and Stop leaves later tiles empty. Each tile is denoised on its own with a
  64 px margin; seams are not measured against a whole-image denoise. (Default: accept.)
- A dump holds the whole accumulation (80 B per pixel with passes, before zstd), so dumps of
  large passes renders are hundreds of MB. (Default: accept.)
- Map-only emitters use the layer's mean emission for their power, so a texture with a few
  bright texels is picked as often as an evenly dim one. (Default: accept.)
- Subsurface scattering is thin: a full leaf block scatters like two sheets, not a volume.
  At most 255 material overrides are used. (Decided M14.)
- Preetham's zenith luminance is brighter than measured clear skies: sky light on the ground
  is ~45 % of direct sunlight at 45° (measured: ~15–25 %), so shadows are lighter than real.
  (Default: keep the published model; lower `sky.intensity` if needed. Hosek–Wilkie later.)
- The Preetham model is poor for the sun near and below the horizon (no real twilight
  colours, no night sky). (Decided M12: Nishita for new projects; old files keep Preetham.
  Night lighting with moon and stars: done in M12 task 10.)
- The moon is a sprite at the sun's angular size (no own size setting), lit by a white
  light that isn't dimmed or reddened near the horizon; stars don't turn with the time of
  day. Moon texture names for 26.x (`environment/celestial/moon/<phase>.png`) follow the
  sun's; not checked against a real 26.x jar. (Default: accept; revisit if renders or a
  jar show otherwise.)
- The Nishita table samples the Mie glow round the sun every 1.4° of azimuth, and single
  scattering misses the extra brightness multiple scattering gives at deep twilight.
  (Default: accept; a bigger table or multiple scattering if renders show it.)
- Light groups split by source only: fog in-scattering belongs to the light that scattered,
  and there is no indirect-only or direct-only pass. Pass layers in the EXR stay noisy when
  the beauty is denoised. (Decided M15.)
- The frame budget is fixed at 12 ms of GPU passes per displayed frame. Since ADR 0056 a
  frame never waits on more than one band beyond it, and nothing is queued while the GPU is
  busy; the GPU then idles a little between frames, so the viewport's full render is
  somewhat slower than an unbounded queue (not measured yet). Wall-time measuring
  overestimates when other work is queued, which only lowers the count. (Decided M15,
  amended by ADR 0056.)
- Memory: quads are stored per instance (~56 B each plus lists), on top of the preview's
  meshes. Instancing by block state or dropping the preview's copy may be needed for big
  worlds. (Default: accept for M2; revisit in M8.)
- The albedo view picks mip levels from an estimate, so distant textures can differ slightly
  from the preview. (Default: accept; the path view samples full-resolution texels with jittered rays.)
- Both engines upload their own world copy and texture array, even when the path tracer
  isn't selected. (Default: accept for M2; upload lazily if memory gets tight.)
- Rays exactly along a free edge (no neighbouring face) can miss it (half-open cells).
  (Default: accept; neighbouring faces cover shared edges.)
- Temporal denoising follows the camera only: moving props and animated textures aren't
  reprojected (their pixels fail the tests or are clamped), tiled frames aren't blended,
  and a resumed job restarts the history at its first frame. (Decided M20, ADR 0045.)
- Denoising uses the accumulated aux images without prefiltering (`cleanAux` off). OIDN
  recommends prefiltering for final frames; that needs either a fixed `oidn` crate (its
  `clean_aux` parameter name is wrong and it can't run aux-only filters) or our own code on
  `oidn::sys`. (Default: accept; revisit if denoised textures look soft at low spp.)
- The default `_n` texel (128, 128, 255) decodes to x = y = 1/255, so with PBR on, surfaces
  without a normal map are tilted by 0.2° (found by the M4 metal-feature test). Harmless so
  far. (Default: leave as the LabPBR decode gives it; revisit if a test or image shows it.)
- Spectral vs RGB rendering? (Default: RGB.)
- Rough metals lose energy (single-scattering GGX), so they look slightly darker than real.
  (Default: accept; Kulla–Conty compensation if packs look wrong.)
- Unmapped textures (and `_s` green 0) have no specular lobe at all, not even grazing
  Fresnel, to keep the vanilla look. (Decided M3; revisit if mixed packs look odd.)
- Normal-mapped bounces that point into the surface are absorbed, so strongly bumped
  surfaces come out slightly darker than an energy-conserving microfacet normal-mapping model
  would give. (Default: accept; revisit if packs with deep normals look too dark.)
