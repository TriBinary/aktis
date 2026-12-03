# Path tracer (`aktis-pt`)

## Purpose

Photoreal, progressive, GPU path tracing of Minecraft scenes, with PBR materials.

## Status

**Working** (M2 and M3 scope: LabPBR normal maps, specular materials and emission maps, tested
with a real pack; M4: denoising, block light, glowing blocks as lights, water and fog). Working: the acceleration structure (`accel::QuadGrid`) with a CPU
reference traversal; the `PathTracer` engine with GPU upload, the WGSL traversal and the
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
| Build | Parallel (rayon): bounds, (cell, quad) pairs, parallel sort, emit |
| Reference | `trace_brute_force` tests every quad; tests compare the two |

Measurements: `cargo test --release -p aktis-pt --test accel_real -- --nocapture` with the
real-asset variables (see `docs/dev/testing.md`) prints memory, build time and CPU trace
speed for a real world; generated-world numbers are under "Performance".

### Engine (`PathTracer`, Working)

```text
PathTracer::new(gpu)
pt.upload_world(gpu, &quad_grid, mesh.origin, assets.textures())   replaces the world
pt.render(gpu, &FrameInput)   one pass (compute dispatch, 8×8 workgroups)
pt.read_features(gpu)         Option<Features { size, albedo, normal }>: means so far (blocking)
```

| Piece | Detail |
|---|---|
| Shader | `shaders/trace.wgsl`: `trace()` is a line-by-line port of `QuadGrid::trace` (keep them in step); `BIG = 1e30` replaces infinity. A unit test validates it with naga, so CI (no GPU) catches WGSL errors. No writes to a vector component with a runtime index (`v[k] += …`): FXC, the DX12 compiler, rejects them, so `dda_step`/`dda2_step` update `cell`/`t_next` with a masked `select`. |
| Bindings | Uniform `Frame` (camera rig, grid min/dims, quad count, size, sample index, view, sun, sky, exposure scale, sun irradiance, max bounces, roulette start, LabPBR flag `config.z`); read-only storage: quads, bricks, brick data, lists; block texture array + sampler (shared `aktis_render::textures`); output storage texture; read-write accumulation buffer (`vec4<f32>` per pixel, `DeviceLimit` if it exceeds the storage-buffer limit); bindings 10, 11: LabPBR `_n` and `_s` arrays (same layers as the block textures, linear; 1×1 defaults and flag 0 when the world has no maps, so the shader returns `DEFAULT_NORMAL`/`DEFAULT_SPECULAR` without sampling); binding 12: read-write feature buffer (two `vec4<f32>` per pixel, see "Denoiser features"; `DeviceLimit` like the accumulation); binding 13: the light list (alias table, see "Glowing blocks as lights"; one zeroed entry without lights); binding 14: the far terrain (`far::FarField`, one buffer; 4 zero bytes without, see "Far terrain"); binding 15: the lens mask CDF (`R32Float` texture, see "Camera ray"; 1×1 for a round lens). 8 storage buffers in all, the 8 per stage every device allows. Frame: `params.y` = total light power, `lights.x` = lights to sample (0 = light sampling off), `lights.y` = water texture layer + 1 (0 = no water); `fog` = (density, falloff, base, g), `fog_color` = albedo; `far_min`, `far_dims`, `far_misc` describe the far terrain (`far_dims.x` = 0: none); `lens` = (lens radius, focus distance, 1 = sample the lens mask, eye separation for the VR projections) (M11); `motion.x` = camera snapshots across the shutter (0 = no motion blur), `shutter` = 8 × (eye, forward, right, up) (M11 task 8); `projection` = (0 perspective, 1 orthographic, 2 fisheye, 3 stereographic, 4 equirectangular, 5 panoramic slot, 6/7/8 ODS left/right/stacked; orthographic view height; angle per pixel, `CameraRig::pixel_angle`; fov_y in radians) (M11) |
| Output | `Rgba8Unorm` storage texture (`STORAGE_BINDING \| TEXTURE_BINDING \| COPY_SRC`) holding sRGB-encoded values, the same convention as the preview's display view; recreated on resize |
| Limits | `upload_world` fails with `DeviceLimit` if a buffer exceeds `max_storage_buffer_binding_size`/`max_buffer_size`; with no world (or no quads) only the sky is drawn |
| Bands | A pass is split into bands of rows of at most `MAX_PIXELS_PER_DISPATCH` (2¹⁹ ≈ 524 k) pixels, a multiple of the 8-row workgroup; each band is its own submission, selected by a dynamic offset into a small uniform buffer of `(first_row, end_row)` pairs written once per size. No single submission runs long enough to trip the Windows GPU watchdog (TDR, ~2 s) on slow GPUs or big images. 1280×720 = 2 bands, 3840×2160 = 16 |
| Progress | `progress()` = passes / target; `reset()` restarts (the next pass overwrites the sums, features included). Target: `settings.target_spp` (default 256) for the path view and the AOV views (`PtView::is_progressive`), 1 for the other debug views |
| Settings | `PathTracerSettings { view: Path \| Albedo \| NormalMap \| SpecularMap \| AlbedoAov \| NormalAov, target_spp, max_bounces (5), pbr (true), light_sampling (true) }`; `light_sampling` = sample glowing quads as lights (off only for tests and comparisons; not in the UI); `pbr` = use the LabPBR maps in the path view when the world has them (`has_pbr_maps()`): frame flag `config.w` = maps bound and `pbr`, while `config.z` (maps bound) keeps the map views working with PBR off; off runs the no-maps integrator, so the image equals the world without maps; changing view, bounces or `pbr` needs a reset (the app invalidates the viewport); a higher `target_spp` just continues. The app's controls: `docs/subsystems/app.md` |
| Alpha | `accept`: opaque quads always; cutout where alpha ≥ 0.5; translucent where alpha > 0 (sampled at the hit's mip level) |
| Mip level | Path view and AOV views: level 0 (full-resolution texels; jittered samples anti-alias). Debug views: estimate of the preview's level: pixel footprint `t · (2·tan(fov/2)/height) / abs(cos θ)` × UV per block × layer size, `log2` |

**Path view** (default), one sample per pixel per pass:

| Step | Detail |
|---|---|
| Camera ray | Jittered position inside the pixel (anti-aliasing); PCG random numbers seeded by pixel index, sample index and the animation frame (`FrameClock::frame`, in `lights.z`; M7). Frame 0 and stills add nothing to the seed, so still images are unchanged; every other frame gets its own noise, and the same frame always renders the same image. Thin lens (M11, `camera_ray`, mirror of `CameraRig::lens_ray`; ADR 0025): with `camera.aperture` > 0 the ray starts on a disk of that radius round the eye in the `right`/`up` plane (Shirley–Chiu concentric mapping of two more random numbers) and aims at the pinhole ray's point on the focus plane (`focus_distance` along `forward`), so that plane stays sharp. Aperture 0 draws no extra numbers: pinhole images are bit-identical to before. Lens shift (M11 task 4): `image_window` adds `2·shift` (image heights) to the pixel's place on the image window (`right.w`, `up.w`), as `CameraRig::ray_dir`. Orthographic (M11 task 5; `Frame.projection`: x = 1, y = view height in blocks): `pinhole_ray` (mirror of `CameraRig::ray`) starts every ray on the camera's plane, `height / 2` per half image height off the eye, pointing along `forward`; the thin lens then works from that start. Texture mip levels use a constant pixel footprint (`height / image height`) instead of one growing with distance. Wide projections (M11 task 6): `wide_dir` (mirror of `CameraRig::wide_dir`) gives the direction from the eye; no lens, no shift; mip footprint = distance × `projection.z`. A fisheye's pixels past 180° from the view direction get a zero direction and are drawn black (empty denoiser features) in every view. VR stereo (M11 task 7): `ods_ray` (mirror of `CameraRig::ods_ray`) offsets each ray's start by half the eye separation (`lens.w`) × cos(latitude), sideways from its direction; stacked puts the left eye on top. Motion blur (M11 task 8; ADR 0025): ray generation reads the camera from private `cam_*` values that `set_camera` fills per sample: the frame's camera, or, when `FrameInput::shutter` holds cameras that move (`shutter_uniform`; equal snapshots count as none), the camera at one more random time, linear between the two nearest snapshots with the basis made orthonormal again. Only the path and AOV views blur; no extra random number is drawn without motion, so those images are unchanged. The lens applies to the path and feature views only; the albedo and map views use `pinhole_ray` (one fixed sample per pixel). Aperture shapes (M11 task 3, `lens`): a circle uses the concentric mapping; every other shape is a `LensMask` of 256² weights over the unit lens square, rasterized in code (`LensMask::shape`: hexagon flat on top, pentagon and five-pointed star with a corner/point up, a Gaussian with σ = 0.4) or from the user's image (`LensMask::from_luma`, set with `PathTracer::set_aperture_mask`). The engine uploads its CDF (each row's conditional, then the row marginal) when the shape or mask changes; `sample_lens_mask` finds a row and a column by binary search and a uniform point inside the texel, so lens points are importance-sampled by the mask. Behind the focus plane the bokeh is the shape upright, as the image shows it. A Mask shape without a mask is a circle. Built from the shapes' geometry; Chunky's `ApertureShape` and its mask images were not used |
| Hit | Both faces of every quad are surfaces; geometric normal n_g = `edge_a × edge_b`, flipped towards the ray; shading normal n = n_g, or from the normal map when the world has LabPBR maps (see "Normal mapping" below); colour c = texture (level 0) × tint, linear, alpha a = texture alpha. Cutout texels with a < 0.5 (and fully clear translucent texels) are skipped by the traversal itself, for camera, shadow and bounce rays alike |
| Fog | In the air, when `fog.density` > 0 (see "Fog"): a free-flight distance per segment; an event before the next surface scatters there (× fog colour) with the HG phase function: sun and light samples, then a phase-sampled bounce |
| Water | Water surfaces (see "Water") aren't translucent blocks: the ray reflects with the Fresnel probability or refracts, switching the medium; inside water each segment multiplies the throughput by `exp(−σ d)`. Not bounces (counted with pass-throughs, at most 16) |
| Translucent | With probability a the hit is a diffuse surface of colour c; otherwise the ray continues straight on (no refraction), throughput × c. Pass-throughs aren't bounces; at most 16 per path. Rays that haven't bounced (camera rays, also through glass) still see the sun disk |
| Emission | Each surface hit adds `throughput × c × light/15 × 4` (`EMISSION_RADIANCE`), light = the vertex's 0–15 level (lava 15, model elements with `light_emission`, blocks lit by their state from the block light table in `render-core.md`: glowstone, torches, lit furnaces…). With LabPBR maps: `max(light/15, e) × 4`, e = the `_s` alpha's emission (0–254 → 0–1, 255 = none), so a map can make any texel glow but never dims a glowing block (`aktis_pt::color::emission`). Counted fully on camera rays (bounce 0); after a bounce, a quad that light sampling can pick is weighted by MIS against it (power heuristic, see "Glowing blocks as lights") |
| Lights | When the world has glowing quads: at every surface vertex one shadow ray to a point on a light picked by power (see "Glowing blocks as lights"), weighted by MIS against the BRDF (full weight at the last vertex) |
| Sun | At every hit a shadow ray towards a uniformly sampled point of the sun disk (cone of radius `sun.angular_diameter / 2`; the exact direction for 0) → soft shadows; adds `throughput × c × E_rgb · T · max(n·l, 0) / π` (only if also n_g·l > 0: light from below the real surface never counts), `E_rgb` = sun irradiance after the atmosphere (see Sky and sun). With LabPBR maps: `throughput × f(v, l)·(n·l) × E_rgb · T × w`, f = the material's BRDF (see "Materials" below), w = power-heuristic MIS weight against BRDF sampling (1 for a point sun). Transmittance T: 0 at the first opaque/cutout surface, × (1 − a)·c per translucent layer (the expected value of the path choice, so shadows through glass are smooth); up to 16 layers |
| Bounce | Without maps: cosine-weighted direction around n (Duff et al. basis), throughput × albedo (Lambert BRDF × cos / pdf). With maps: sampled from the material's lobes, throughput × f·cos / pdf (mixture pdf). A direction below the geometric surface (n_g · d ≤ 0, possible with a tilted n) ends the path (absorbed); up to `max_bounces`; Russian roulette from the 3rd bounce (survival = max throughput channel, 0.05–0.95) |
| Sky | A ray that hits nothing adds `throughput × sky_radiance(dir)` (Preetham); nothing if it leaves the world under water. Camera rays (bounce 0) also add the sun disk's radiance inside the disk (also through water). Bounce rays: without maps they don't (the shadow rays already count the sun); with maps a bounce ray inside the disk adds it × the MIS weight of its BRDF density against the sun's (1/Ω). After a water event since the last bounce: reflections only → the disk counts fully, any refraction → not at all (ADR 0013) |
| Offset | Secondary rays start 10⁻³ blocks off the surface along the geometric normal |
| Features | At the first surface the path scatters at: albedo and shading normal (see "Denoiser features"); no random numbers used, so the image is unchanged |
| Output | NaNs dropped, radiance clamped to 10⁶ (the sun disk is ~4·10⁴ and must pass); added to the accumulation; mean × `2^camera.exposure` → ACES fit → sRGB → output (ADR 0008; CPU mirror `aktis_pt::color`). The features are added to the feature buffer in the same pass |

### Far terrain (`far`, M8 task 7, Working)

`FarField::build(&far_terrain, &lod_palette, mesh_origin)` packs the far columns
into one `u32` buffer; `PathTracer::upload_far` / `clear_far` (cleared with the world too).

| Piece | Rule |
|---|---|
| Data | Max top per 8 × 8 chunk group, per chunk (first column, level, max top), per column (surface top and water top, 16 bits each + 2048; the surface block's sRGB colour in its column's biome; the biome's water tint, M10). 12 B per column plus 8 B per chunk of the far square (8.2 MiB of chunk table at far radius 512) |
| Boxes | A column is a box from y −64 up to its surface (the preview's boxes); a wet column adds a water plane at its top, 114/1024 below the block top (the detail mesh's source height) |
| Walk (`trace_far`, CPU reference `FarField::trace`) | Clip to the far square and below the highest top; a 2D walk over groups, then chunks, then cells, skipping any group or chunk whose max top lies below the ray over it (1/1000 block slack); in a cell: the side the walk came in through if the ray is below the top there, the top from above, the water plane from above (or from below with `both`). Checked against brute force on 800 random rays |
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
| Unused | Porosity, SSS, `_n` AO and height |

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
`sample_distance`, `hg_phase` and HG sampling.

| Piece | Detail |
|---|---|
| Free flight | Each segment in the air: `t = fog_sample_distance(y, dir.y, u)` (exact inversion of the closed-form optical depth; BIG when the ray gets through, only going up); `t` < next surface (or a miss) → scattering event. Passing segments keep their throughput (the probability is the transmittance). One random number per segment, only with fog |
| Event | throughput × fog colour; features (if first): albedo = that, normal 0; sun sample `p(cos) · E · T` (MIS against the phase density with PBR, like a surface); light sample with `sample_lights(…, fog_scatter = true)` (phase instead of BRDF); bounce: HG-sampled direction, `last_pdf` = its phase density; counts as a bounce (Russian roulette, `max_bounces`) |
| Shadow rays | × `exp(−optical depth)` on each air segment (to infinity for the sun: finite going up), so fog casts shadows and shows shafts |
| Water | No fog under water; it resumes when a path refracts out |
| Off | `fog.x = 0`: no extra random numbers, images unchanged |

Checks (GPU tests, Metal): a glowing wall 5.5 blocks away through black fog, `L e^(−τ)`: 1.1564
vs 1.1606; white fog lit by a point sun from the side in front of a black wall (0 bounces),
`E · p(cos θ) · T_sun · (1 − e^(−σD))`: [0.02622, 0.02128, 0.01475] vs [0.02620, 0.02127,
0.01474]. Real world (Test save, `AKTIS_TEST_FOG=0.03`: base y 63, falloff 0.05): 6.76 /
27.79 / 34.54 ms/spp at 0 / 2 / 5 bounces (11.3 without fog at 5), 17.8 with light sampling
off; noisier per sample (denoise helps).

### Water (`water`, Working)

ADR 0013. `aktis_pt::water` is the CPU mirror of the water code in `trace.wgsl` (keep them in
step).

| Piece | Detail |
|---|---|
| Water quads | The `block/water_still` layer in the translucent pass (`has_water()`; found at upload, `lights.y`). Front normals point out of the water |
| Surface | Smooth dielectric, `WATER_IOR` 1.33, flat (mesh slopes, no waves). `fresnel_dielectric(cos_i, η)` (exact, unpolarized; 1 beyond the critical angle); reflect with that probability, else WGSL `refract`; offsets along the facing normal. Texture unused; no η² radiance scaling |
| Medium | `Medium { inside, sigma }`; σ = −ln(tint) / `ABSORPTION_DISTANCE` (8 blocks: light is filtered by the tint after 8 blocks); switched at refractions; throughput × `exp(−σ d)` per segment inside |
| Camera | `camera_medium`: trace straight up; the first water face seen from behind (before an opaque surface, skipping translucent ones) → under water. One trace per sample, only in worlds with water |
| Shadow rays | `transmittance(_to)(…, medium)`: water faces pass 1 − Fresnel (unbent, no caustics) and switch the medium; absorption inside; leaving the world under water → 0 |
| Double counting | Refraction since the last bounce → the sun disk and glowing quads found by the path aren't counted (the unbent shadow rays did); reflections only → counted fully; camera paths always |
| Features | Water events are skipped; the first surface behind gives the features (tinted by the absorption) |

Checks (GPU tests, Metal; closed forms, linear radiance): floor under 2 blocks of water lit
by an overhead sun, (1 − F0)² e^(−2σd) albedo E / π: [0.1298, 0.2153, 0.3560] vs [0.1300,
0.2156, 0.3564]; a glowing wall reflected at 74°–76°, F × L: 0.4291 vs 0.4260 (F = 0.212);
an underwater camera 5.5 blocks from a glowing wall, L e^(−5.5σ): within 0.1 %. Real world
(Test save, radius 8): 11.30 ms/spp at 5 bounces (9.86 before water, +15 %).

### Glowing blocks as lights (`lights`, Working)

ADR 0012. `aktis_pt::lights` is the CPU mirror of the light sampling in `trace.wgsl` (keep
them in step).

| Piece | Detail |
|---|---|
| Lights | Quads with a vertex light level > 0 (lava, model `light_emission`, the block light table in `render-core.md`). LabPBR map-only glow isn't sampled; bounces find it. `PathTracer::light_count()` |
| List | `LightList::build(quads)`: alias table (Vose) over `power = area × level / 15`; `LightEntry { quad, prob, alias }` (16 B, `alias` is `other` in WGSL, a keyword); built at upload, logged with the quad count |
| Pick | `u_bucket` → entry, `u_coin < prob` → its quad, else the alias's. Probability `level / total power` (area cancels with the uniform point) |
| Point | Uniform on the parallelogram `origin + u·edge_a + v·edge_b` (triangles: half the area, points with u + v > 1 folded to (1 − u, 1 − v)); both sides emit. Density `pmf · d² / (area · \|cos θ_light\|)` |
| Shadow ray | `transmittance_to(p, l, d − max(10⁻³, 10⁻⁴ d))`: opaque blocks it, translucent layers attenuate (like the sun); the sampled texel must pass the alpha test |
| Emitted | albedo × max(level / 15, map emission with PBR) × 4; × texel alpha for translucent quads (a translucent hit is a surface with probability alpha) |
| BRDF | Lambert `albedo / π · cos` (pdf `cos / π`) without maps; `brdf_eval` / `brdf_pdf` with maps |
| MIS | Power heuristic both ways; the hit side uses the distance from the last scattering point (`seg_t`, through translucent layers) and the bounce's pdf (`last_pdf`, also tracked for the Lambert path now); weight 1 for the light sample at the last vertex |
| No lights | `lights.x = 0`: no extra random numbers or rays, images as before |

Checks (GPU tests, Metal): a floor 5 blocks from a glowing cube, no sun or sky, 3 bounces
with light sampling vs 4 hit-only:

| Floor / light | Mean (4096 spp vs 16384 hit-only) | RMSE at 16 spp (sampled vs hit-only) |
|---|---|---|
| Lambert / glowing cube | 0.00177 vs 0.00176 | 0.0010 vs 0.0126 |
| GGX dielectric / glowing cube | 0.00076 vs 0.00074 | 0.0005 vs 0.0045 |
| Lambert / translucent glowing cube | 0.00110 vs 0.00111 | 0.0078 vs 0.0238 |

An analytic integration of the direct light at the image centre (2.5 blocks from the light)
lies between the two estimates (light sampling +0.6 %, hit-only −0.5 %, 65 536 spp each).

### Sky and sun (`sky`, Working)

`SkyModel::new(&scene)` computes per-frame constants on the CPU; the shader evaluates the
same formulas per direction. `SkyModel::radiance(dir)` is the CPU mirror (tests compare them).

| Piece | Detail |
|---|---|
| Sky | Preetham et al. 1999: Perez distribution `(1 + A e^(B/cos θ)) (1 + C e^(Dγ) + E cos²γ)` for luminance Y and chromaticity x, y; coefficients and zenith values from `sky.turbidity` (clamped 1.7–10) and the sun's zenith angle; xyY → XYZ → linear sRGB. Directions below the horizon take the horizon's colour in the same compass direction |
| Units | Zenith luminance (kcd/m²) × 1000 × π / 100 000: 100 000 lux of sunlight ↔ irradiance π. × `sky.intensity` |
| Sun colour | Transmittance `exp(−(τ_Rayleigh + τ_aerosol) · air mass)` per channel at 680/550/450 nm; Rayleigh after Hansen & Travis, aerosols by Ångström (α = 1.3, β from turbidity, Preetham), Kasten–Young air mass. Normalized so an overhead sun through a turbidity-3 sky gives `SUN_IRRADIANCE` = π (green). × `sun.intensity` |
| Sun disk | Radiance = irradiance / disk solid angle `2π(1 − cos r)`; none for `angular_diameter` 0 |
| Night | Sun below the horizon: no sunlight; sky colours of a sun on the horizon, fading (quadratically) to black at −6° |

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
| Buffer | `features[2i]` = (albedo sum, sample count), `features[2i + 1]` = (normal sum, 0); written over on the first pass after a reset |
| Readback | `read_features` → `Features` with the means (normals are means of unit vectors: length ≤ 1, as OIDN expects); `None` before the first pass or after a reset |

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
| `show_denoised(gpu, &image, exposure)` | If the image's stamp and size match the current accumulation: uploads it (`vec4<f32>` per pixel, a = 1, buffer created on first use) and runs the display pass into the output texture; returns `false` (and changes nothing) for a stale image. `showing_denoised()` is true until the next pass or `show_raw` |
| `show_raw(gpu, exposure)` | Runs the display pass over the accumulation: the raw image again (or with a new exposure) without tracing |
| Display pass | `shaders/display.wgsl`, its own pipeline and bind group (uniform, one read-only buffer, the output texture; so `trace.wgsl` keeps its storage-buffer count): rgb / a × 2^EV → ACES fit → sRGB, the path view's colour pipeline (ADR 0008; keep in step) |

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

### Performance

Generated world (`tests/pt_bench.rs`: radius 8, hills, caves, trees and translucent ice;
1.22 M quads), Apple M5 Max (Metal), release build, 1280×720:

| Step | Result |
|---|---|
| Quad grid | 82 MiB (1.67 M occupied cells, 2.44 M list entries, 16.6 k of 24.5 k bricks filled); built in 33 ms, uploaded in 8 ms |
| Albedo view | 0.9–1.5 ms per pass |
| Path view | 1.5–1.7 ms/spp (0 bounces), 5.7–7.2 ms/spp (2), 5.9–7.4 ms/spp (5) |

So 256 spp take ~2 s of GPU time at 1280×720. The app adds one sample per frame, so on a
60 Hz display 256 spp take ~4.3 s.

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
| Sky | Done: Preetham (see Sky and sun). HDR skymaps later. |
| Accumulation | Done (ADR 0008): linear `f32` storage buffer, tonemapped in the same pass. |
| Denoise | Done: features, OIDN on the CPU, display pass (see "Denoiser"); app controls in `app.md`. |
| Shaders | WGSL in `crates/aktis-pt/shaders/`. |

## Open questions

- The debug views (albedo, maps) stay pinhole. Aperture shapes can't be turned; a mask
  is 256² texels, so very large bokeh shows its texel steps faintly. (Default: accept.)

- Translucent blocks other than water treat alpha as "fraction that scatters diffusely" and
  filter the rest by their colour; glass doesn't refract. (Decided M4: only water refracts.)
- Fog is expensive where thick (≈ 3× per sample on the test save at density 0.03): every
  scattering event pays a sun and a light shadow ray. (Default: accept; a cheaper light
  choice in fog later if needed.) The preview's fog is a plain fade, not lit.
- Water: no caustics (shadow rays cross the surface unbent), no scattering inside water, no
  waves, one clarity constant (8 blocks) for every world; the vanilla texture is ignored.
  (Defaults: accept for M4; caustics, murky water via the fog medium and a clarity setting
  later.)
- With the block light table, a block's whole model glows (a torch's stick too) unless a
  LabPBR map says otherwise. (Decided M4.)
- The light list ignores distance: far lava takes picks from a nearby torch, and every
  vertex pays a shadow ray even where lights contribute little (+33 % per sample on the real
  test saves). (Default: accept for M4; light grid or BVH if many-light scenes are noisy.)
- Across the whole light-sampling test image, light sampling comes out ~0.4 % brighter than
  hit-only at 2.5 blocks from the light, a little more than hit-only's estimated noise;
  against an analytic value at the centre both are within 0.6 %. (Default: accept; look again
  if a scene shows a visible difference.)
- LabPBR map-only emitters (level 0) aren't sampled as lights. (Default: accept; they'd need
  a scan of the emission maps.)
- Preetham's zenith luminance is brighter than measured clear skies: sky light on the ground
  is ~45 % of direct sunlight at 45° (measured: ~15–25 %), so shadows are lighter than real.
  (Default: keep the published model; lower `sky.intensity` if needed. Hosek–Wilkie later.)
- The Preetham model is poor for the sun near and below the horizon (no real twilight
  colours, no night sky). (Default: fade to black by −6°; night lighting with moon/stars
  later.)
- One sample per pixel per frame: the display rate (e.g. 60 Hz) limits how fast an image
  converges even when the GPU could do more. (Default: several passes per frame within a
  time budget, later.)
- Memory: quads are stored per instance (~56 B each plus lists), on top of the preview's
  meshes. Instancing by block state or dropping the preview's copy may be needed for big
  worlds. (Default: accept for M2; revisit in M8.)
- The albedo view picks mip levels from an estimate, so distant textures can differ slightly
  from the preview. (Default: accept; the path view samples full-resolution texels with jittered rays.)
- Both engines upload their own world copy and texture array, even when the path tracer
  isn't selected. (Default: accept for M2; upload lazily if memory gets tight.)
- Rays exactly along a free edge (no neighbouring face) can miss it (half-open cells).
  (Default: accept; neighbouring faces cover shared edges.)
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
