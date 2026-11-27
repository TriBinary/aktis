# Testing

## Layout

- **Unit tests:** `#[cfg(test)] mod tests` next to the code.
- **Integration tests:** `crates/<crate>/tests/*.rs`.
- **Fixtures:** `crates/<crate>/tests/fixtures/`, **self-made only** (ADR 0002). Folder
  layouts are preferably built in temp folders by the test itself (see `install.rs` tests).

## Real-asset tests (opt-in)

Tests that need a real client jar or world read paths from environment variables and skip
when they are unset:

| Variable | Meaning |
|---|---|
| `AKTIS_TEST_LAUNCHER_DIR` | Vanilla `.minecraft`, Prism data folder or Prism instance folder (`aktis-assets/tests/install_real.rs`) |
| `AKTIS_TEST_CLIENT_JAR` | Path to a Minecraft client jar (`aktis-assets/tests/stack_real.rs`, `blockstate_real.rs`, `model_real.rs`: also builds the texture array) |
| `AKTIS_TEST_WORLD` | Path to a save folder (`aktis-world/tests/world_real.rs`: loads 9×9 chunks around spawn; `aktis-render/tests/mesh_real.rs` with the jar) |
| `AKTIS_TEST_RADIUS` | Chunk radius for `mesh_real.rs` and `preview_real.rs` (default 4); prints timings and counts |
| `AKTIS_TEST_PNG` | `preview_real.rs` saves its 1280×720 frame here (look at it to check rendering) |

These never run in CI.

## GPU tests

Current GPU tests: `aktis-render/tests/preview_gpu.rs` (renders a red cube, checks the face
and sky pixel colours) and the opt-in `preview_real.rs`.

CI runners have no usable GPU. GPU tests must request an adapter and **return early (pass) if
none is found**, logging that they were skipped.

## Current tests

| Crate | What's covered |
|---|---|
| aktis-assets | Resource location parsing/paths; asset stack priority; install discovery (vanilla + Prism layouts built in temp folders, `InstanceDir`, fallbacks, broken instances); asset stack reads over a generated jar, zip pack and folder pack (priority, listing, `pack.mcmeta`, path validation, bad zips); blockstates (variant order and subsets, multipart `OR`/`AND`/`|`/`!`, weighted spread and determinism, invalid files); block models via a temp folder pack (parent chains, texture variables and objects, default UVs, face/element/blockstate rotation, `rescale`, `uvlock`, shading fields, cycles and bad files); texture array via generated PNGs (layers, alpha kinds, missing/corrupt textures, nearest upscaling, animation frames, linear alpha-weighted mips) |
| aktis-scene | TOML round-trip; defaults for missing fields; camera forward/right and sun direction conventions; default camera looks slightly down |
| aktis-render | Meshing on a handmade pack: face counts (single cube, neighbours, section borders, slabs, glass/glass and glass/stone), pass split, tint/shade/emission in vertices, selection edges, unknown blocks; 16-byte vertex round trip; quad index pattern; tint table. GPU: preview render + readback |
| aktis-app | Command-line parsing (flags, `=` form, errors, help); fly camera (movement directions, sprint, diagonal speed, look clamping, scroll speed range); viewport pixel size; frame-rate readout; selection clamping and chunk count; load request only with an existing instance, client jar and `level.dat`; overview camera. The window itself is checked by hand |
| aktis-world | `level.dat` (26.x and old spawn fields, gzip errors); selection helpers; block-state interning; grid clipping; palette unpacking; loading a generated 26.x world (all palette forms, region grouping, negative coordinates, not-full/missing/corrupt chunks, height and column clipping) |
