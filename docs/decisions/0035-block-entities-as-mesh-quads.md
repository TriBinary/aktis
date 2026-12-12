# 0035: Block entities are meshed into the shared world mesh from Aktis's own geometry tables

- **Status:** Accepted (M16 tasks 2–3; per-state models since task 5; pots, bells, books and conduits in task 6; beacon beams, end portals and gateways, and flames in task 7; extended to mobs, armor stands and players in M17, and to special items and copper golem statues in M17 task 6)
- **Date:** 2026-12-04
- **Extends:** [ADR 0015](0015-shader-pack-geometry.md)

## Context

The game draws some blocks in code from their block entity (sign text, banners, heads,
chests, shulker boxes…): no JSON model describes them, and their look depends on NBT. The
geometry lives in the game's Java code, which Aktis can't ship or copy. M4 already put
entities into the shared `WorldMesh` so all engines draw them.

## Decision

1. **Mesh quads, like entities:** `mesh_block_entities(&grid, &assets, &mut mesh)` adds the
   quads to the sections of the same `WorldMesh`, through the entity sink. Preview, path
   tracer and shader packs draw them with no change of their own.
2. **Aktis's own tables:** each kind's boxes, sizes and placement are written out in Aktis's
   code from the game's documented behaviour (cross-checked against Chunky, read only).
   Textures always come from the user's jar or packs.
3. **Block origin for shader packs:** their quads carry `QuadKind::Block` and the block's
   state, so packs see them as terrain with the block's `mc_Entity` id until M19 adds
   `gbuffers_block`.
4. **Prepared with the assets:** `MeshAssets::build_for_grid` reads the grid's block
   entities, draws their pictures (ADR 0034) and keeps where each landed by block position.
   Blocks whose look depends only on their state (chests, beds, shulker boxes, …) will be
   extra per-state models instead (M16 decision 5).

## Amendment (M17): entity models

Mobs, armor stands and players from the save follow the same rule (M17 decision 5): their
parts are Aktis's own box tables in the game's model space (`mesh/living.rs`), baked into
the shared `WorldMesh` through the entity sink, with textures, skins and equipment layers
from the user's jar, packs and skin cache packed into the shared texture array. Unlike
block entities their quads carry `QuadKind::Entity`, so shader packs see `mc_Entity` −1
until M19 (M17 decision 15). Placed props will use a separate prop layer instead (M17
decision 4, its own ADR with task 4).

## Amendment (M17 task 6): special items and statues

Items whose definition names a `special` renderer reuse the same tables (chest, shulker
box, conduit, banner, head, pot), so an item matches its block; shields and tridents get
tables of their own. Each renderer's geometry is built where the vanilla definition's
`transformation` puts it, and the item applies `definition transform · vanilla⁻¹`, so packs
that change the transformation still move it. Copper golem statue blocks and items use one
table per pose, taken from the game's published Bedrock geometry samples (numbers only,
converted to the Java model space by `y → 24 − y`), not from Java code. Banners, patterned
shields and heads shown as items are pictures packed with the entity images, like their
blocks'.

## Consequences

- Assets now depend on the grid, not only its states; a live reload rebuilds them (it
  already reloads the whole world).
- Placement is only as good as the tables: each kind needs checking against the game.
- Block entities are frozen (closed lids, still banners).

## Alternatives considered

- **Generate JSON block models at load and feed them to the model baker:** reuses baking,
  but per-position NBT (text, patterns) would need one model per block entity and the baker
  has no per-quad emission.
- **Draw them in each engine:** three implementations of the same geometry.
