<p align="center"><img src="crates/aktis-app/assets/icon/aktis.png" alt="Aktis logo" width="128"></p>

# Aktis

**GPU render studio for Minecraft Java Edition worlds.**

Aktis (Greek *ἀκτίς*, "ray of light") renders your Minecraft worlds on the graphics card, with
two engines:

- **Path Tracer:** photoreal, physically based lighting with PBR resource-pack support.
- **Shader Pack:** your favourite OptiFine/Iris shader packs, outside the game.

Runs on **macOS (Apple Silicon)** and **Windows**.

> **Status: beta (0.1.1).** All planned milestones (M1–M9) are done and tested by hand on
> macOS. Windows is built and tested in CI but not yet smoke-tested by hand. Expect rough
> edges; see the [changelog](CHANGELOG.md) for known limitations and the
> [roadmap](docs/roadmap.md) for what's next.

## Features

- Open any Java Edition world (1.13 to 26.3) from the vanilla launcher, Prism Launcher, MultiMC forks,
  CurseForge or the Modrinth App and select
  an area to render
- Vanilla look from your own Minecraft installation, with resource packs stacked on top
  and the instance's mod assets in between
- Fly-through preview of the selected area
- Progressive GPU path tracing with LabPBR materials (normal and specular maps, metals,
  emission) and denoising (Open Image Denoise)
- Glowing blocks that light their surroundings, refracting water, height fog with light shafts
- Paintings, item frames and block/item display entities
- OptiFine/Iris shader packs with shadows and custom textures (BSL and Complementary
  Reimagined tested), compiled for Metal and DX12/Vulkan
- Animation: keyframe timeline for camera, sun, sky and fog, real-time playback, render
  queue, PNG sequences and MP4/MOV video (ffmpeg included in the download)
- Big worlds: a memory budget, and far terrain out to 512 chunks in every engine around a
  detail area that follows the camera
- A Home screen of recent projects; Image projects (views, background renders, a render
  history with A/B compare) and Video projects (Animate and Deliver pages, output presets,
  a render queue per project); canvas presets; project folders with autosave and recovery
- A simple UI with sensible defaults
- Not yet: shader-pack options, biome tints, mobs and block entities, headless rendering

## Requirements

- Minecraft Java Edition installed (Aktis reads vanilla textures from your copy; it never
  ships Mojang assets)
- A GPU with Metal (macOS) or DirectX 12 / Vulkan (Windows) support

Nothing else to install: the downloads include the denoiser (Open Image Denoise) and an
[ffmpeg](https://ffmpeg.org/) build (LGPL) for video export.

## Download

Each [GitHub release](https://github.com/TriBinary/aktis/releases) has:

| Platform | File | How to install |
|---|---|---|
| macOS Apple Silicon | `aktis-<version>-macos-arm64.dmg` | Open it, drag **Aktis** to **Applications** |
| macOS Intel | `aktis-<version>-macos-x64.dmg` | Same |
| Windows x64 | `aktis-<version>-windows-x64-setup.exe` | Run the installer (no administrator rights needed) |
| Windows x64, portable | `aktis-<version>-windows-x64.zip` | Unzip anywhere, run `aktis.exe` |

They aren't signed with a developer certificate yet, so the first launch shows a warning:

- **macOS:** "Apple could not verify…". Click **Done**, then open System Settings →
  Privacy & Security and click **Open Anyway** next to Aktis.
- **Windows:** SmartScreen's "Windows protected your PC". Click **More info** →
  **Run anyway**.

## Building from source

```sh
git clone https://github.com/TriBinary/aktis.git
cd aktis
cargo run --release
```

The first build downloads Open Image Denoise (~50 MB). Video export in a source build uses
an ffmpeg on your `PATH`, or the one `scripts/build-ffmpeg.sh` builds. More in [docs/dev/getting-started.md](docs/dev/getting-started.md).

## Documentation

Start at [docs/README.md](docs/README.md). Contributors (human or AI) should also read
[CLAUDE.md](CLAUDE.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option.

Minecraft is a trademark of Mojang Studios. Aktis is not affiliated with or endorsed by Mojang
or Microsoft.
