# Aktis

**GPU render studio for Minecraft Java Edition worlds.**

Aktis (Greek *ἀκτίς*, "ray of light") renders your Minecraft worlds on the graphics card, with
two engines:

- **Path Tracer:** photoreal, physically based lighting with PBR resource-pack support.
- **Shader Pack:** your favourite OptiFine/Iris shader packs, outside the game.

Runs on **macOS (Apple Silicon)** and **Windows**.

> **Status: early development.** Milestones M1–M5 are done: Aktis loads 26.3 worlds with
> resource packs, shows a fly-through preview and path-traces it with LabPBR materials,
> glowing blocks as lights, water, height fog, paintings, item frames and display entities,
> and denoises the result. Its shader-pack engine renders worlds with BSL and Complementary
> Reimagined, shadows included (M6, waiting for its smoke test); see the
> [roadmap](docs/roadmap.md).

## Features

- Open any Java Edition world (26.3) and select an area to render
- Vanilla look from your own Minecraft installation, with resource packs stacked on top
- LabPBR materials (normal and specular maps, metals, emission)
- Progressive GPU path tracing with denoising (Open Image Denoise)
- Glowing blocks that light their surroundings, refracting water, height fog with light shafts
- Paintings, item frames and block/item display entities
- OptiFine/Iris shader packs with shadows and custom textures (BSL and Complementary
  Reimagined tested), compiled for Metal and DX12/Vulkan
- Simple UI with sensible defaults
- Planned: shader-pack options, mobs and block entities, animation and video

## Requirements

- Minecraft Java Edition installed (Aktis reads vanilla textures from your copy; it never
  ships Mojang assets)
- A GPU with Metal (macOS) or DirectX 12 / Vulkan (Windows) support

## Building

```sh
git clone https://github.com/TriBinary/aktis.git
cd aktis
cargo run --release
```

More in [docs/dev/getting-started.md](docs/dev/getting-started.md).

## Documentation

Start at [docs/README.md](docs/README.md). Contributors (human or AI) should also read
[CLAUDE.md](CLAUDE.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option.

Minecraft is a trademark of Mojang Studios. Aktis is not affiliated with or endorsed by Mojang
or Microsoft.
