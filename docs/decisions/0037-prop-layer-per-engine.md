# 0037: Props are a small layer of their own in every engine, meshed by the engine from the kept assets

- **Status:** Accepted (M17 task 4)
- **Date:** 2026-12-05

## Context

Props (players and armor stands placed by hand, `[[props]]` in the project) change all the
time: every pose edit, every animation frame. The world mesh takes seconds to build and
upload (the path tracer's quad grid more), so props can't go into it the way save entities
do (ADR 0035). Every engine (viewport, export, render jobs, `aktis render`) must draw them,
and timeline frames change them without the app touching the engines.

## Decision

1. **A prop layer per engine, beside the world.** Save entities stay in the world mesh.
   Props are meshed into a separate `PropMeshes` (one `WorldMesh` per prop, same origin as
   the world mesh) and drawn as:
   - **Preview:** a second vertex and index buffer set, drawn after the world in the opaque,
     cutout and translucent passes.
   - **Path tracer:** a `PropLayer`: the props' quads (binding 24, a storage buffer) and one
     bounding box per prop (binding 23, a uniform table of at most `MAX_PROPS` = 64 boxes).
     `trace_scene` tests the boxes, then their quads, after the grid walk and before the far
     terrain. A prop hit carries its quad as far hits do (`quad = FAR_QUAD`, `fq`), so it
     gets no material override and is not a light.
   - **Shader packs:** a second vertex buffer set drawn after the world in every terrain and
     shadow pass, as entity quads (`mc_Entity` −1), with the world's light.
2. **Engines mesh props themselves.** `RenderEngine::set_prop_source` gives each engine a
   `PropSource` (the world's `Arc<MeshAssets>` and mesh origin). Each `render` calls
   `PropSource::update(&scene.props)`, which meshes only when the props changed. Every
   caller of `render` (viewport, export, jobs, headless) therefore draws props without extra
   wiring, and the timeline's `scene_at` animates them.
3. **Prop textures are always in the array.** The armor stand, the default wide and slim
   skins, and every prop skin file are loaded with the world's assets whether or not a prop
   uses them, so adding a prop needs no asset rebuild. A new skin file does: the app reloads
   with the same blocks (Apply's path) when props name a skin the world lacks.

## Consequences

- A prop edit costs a re-mesh of the props (well under a millisecond each) and a small
  upload; the world is untouched. The path tracer restarts its accumulation.
- The path tracer gains a 9th storage buffer per stage (binding 24). The device is opened
  with the adapter's limits everywhere; Metal allows 31 and DX12/Vulkan far more.
- Rays walk at most 64 boxes after the grid; scenes without props skip the walk.
- Props get no material overrides or light sampling in the path tracer, and no equipment.

## Alternatives considered

- **Props in the world mesh:** every pose edit would rebuild the world mesh and the quad
  grid (seconds), and animation would rebuild it per frame.
- **A BVH over all prop quads:** faster for many props, but 64 boxes of about 100 quads are
  cheap and the table needs no build step.
- **The app meshes props and pushes them to each engine:** every render path (export, jobs,
  headless, timeline frames) would need the same code; a missed path draws no props.

## Amendment (M20 task 6): mobs, equipment and prop items

- **Mob props** (cow, mooshroom, pig, sheep, chicken, squid, glow squid) use the same layer:
  `prop_entity` gives them a save-style `Mob` entity, so they reuse the M17 mob tables.
  They animate position, yaw and head only; the head angles ride on the new `Mob::head`.
- **Equipment** on players and armor stands is a nested `[props.equipment]` table of item
  ids plus a leather dye per armour piece (`head` already names the head angle). No trims,
  glint or other components. It is drawn by the M17 armour and held-item code.
- **Decision 3 grows:** every mob prop texture in every variant and every vanilla armour
  material's layers are always loaded, so picking a mob or a helmet needs no rebuild.
  Held items and non-armour head items can't all be loaded up front (thousands of models),
  so the load takes the props' item ids (`MeshAssets::build_with_prop_items`) and the app
  reloads with the same blocks when a prop names an item the world lacks, as for skins.
- **Gizmo:** the viewport gizmo is painted by the app over the image, not drawn by the
  engines, so this layer stays geometry only.
