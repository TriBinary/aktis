<p align="center"><img src="crates/aktis-app/assets/icon/aktis.png" alt="Aktis logo" width="128"></p>

# Aktis

**GPU render studio for Minecraft Java Edition worlds.**

Aktis (Greek *ἀκτίς*, "ray of light") renders your Minecraft worlds on the graphics card, with
two engines:

- **Path Tracer:** photoreal, physically based lighting with PBR resource-pack support.
- **Shader Pack:** your favourite OptiFine/Iris shader packs, outside the game.

Runs on **macOS (Apple Silicon)** and **Windows**.

## Features

- Open any Java Edition world (1.2 to 26.3) or structure file (`.nbt`, `.schem`,
  `.litematic`) from the vanilla launcher, Prism Launcher, MultiMC forks, CurseForge or the
  Modrinth App, and pick the area to render on a chunk map, with a clip box
- Vanilla look from your own Minecraft installation, with resource packs stacked on top
  and the instance's mod assets in between; biome colours with blending
- Fly-through preview of the selected area, with live reload while the game has it open
- Progressive GPU path tracing with LabPBR materials (normal and specular maps, metals,
  emission), per-block material overrides, refractive glass, subsurface scattering and
  denoising (Open Image Denoise)
- Camera and lens: depth of field with aperture shapes, lens shift, orthographic,
  fisheye, 360° and VR projections, motion blur
- Sky and atmosphere: physical sky, HDRI, skybox, colour and gradient skies, transparent
  background, clouds, moon and stars, layered fog with light shafts
- Water with waves, an endless water plane, clarity, colour and murk
- Block entities and entities: signs with text, banners, heads, chests, beacon beams,
  paintings, item frames, armor stands, players with skins, common mobs, and placeable props
- OptiFine/Iris shader packs with shadows, compute passes, custom textures, coloured block
  light and an options panel (BSL, Complementary Reimagined and Unbound, Photon and
  Sildur's Vibrant tested), compiled for Metal and DX12/Vulkan
- Output: PNG, 16-bit PNG, JPEG and EXR, tonemappers, render passes and light groups,
  adaptive sampling, tiled renders up to 65 536 px, and `aktis render` on the command line
- Animation: keyframe timeline with a graph editor for camera, sun, sky, fog and engine
  settings, animated block textures, real-time playback, render queue, PNG sequences and
  MP4/MOV video (ffmpeg included in the download)
- Big worlds: a memory budget, chunk streaming around the camera, cave culling, and far
  terrain with overhangs out to 512 chunks in every engine
- A Home screen of recent projects; Image projects (views, variants, background renders, a
  render history with A/B compare) and Video projects (Animate and Deliver pages, output
  presets, a render queue per project); templates, several open projects as tabs, dockable
  panels, project folders with autosave and recovery
- English and Simplified Chinese UI; on macOS, the system menu bar and opening projects
  from Finder
- Updates itself from signed releases, with a beta channel
- A simple UI with sensible defaults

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
