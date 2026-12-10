# 0053: A cut-down Noto Sans SC for the Chinese UI

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

M23 task 5 adds a Simplified Chinese UI. The bundled fonts (Inter, JetBrains Mono, GFS Didot;
ADR 0023) and egui's own have no CJK glyphs, so Chinese text draws as hollow boxes. The
font must be licensed for bundling, work the same on macOS and Windows, and not make every
download much larger. Project, world and player names can be Chinese whatever the UI
language.

## Decision

- Bundle **Noto Sans SC** (SIL OFL 1.1, Google Fonts `ofl/notosanssc/`) as
  `assets/fonts/NotoSansSC-Regular-GB2312.ttf`, with `OFL-NotoSansSC.txt`.
- One weight: the variable font pinned to `wght` 400 (fontTools `varLib.instancer`).
  Headings (Inter 600) fall back to it too, so Chinese headings are regular weight.
- Cut to **GB2312** (6 763 hanzi plus its symbols), every character of the Chinese table,
  ASCII, CJK punctuation (`U+3000–303F`) and full-width forms (`U+FF00–FFEF`): about
  7 700 characters, 2.45 MB (the full variable font is 17.8 MB). How it was made is in
  `assets/fonts/README.md`.
- Compiled in (`include_bytes!`) and added **last** in every font family, in every language,
  so Chinese names show in the English UI and Latin text keeps Inter.
- A test (`theme::tests::the_chinese_table_has_every_glyph`) fails when the table uses a
  character the fonts can't draw; the fix is to make the font again with the new text.

## Consequences

- The binary grows by about 2.5 MB; font loading at start-up is a little slower (egui
  parses the font once, glyphs rasterise on demand).
- Characters outside GB2312 that the table doesn't use (rarer names, Traditional-only
  forms) still show as boxes.
- Adding Traditional Chinese or Japanese later needs another font or a wider cut.

## Alternatives considered

- **The full font (17.8 MB, or a static regular cut of all of it, ~10 MB):** covers every
  name, but multiplies the app's size for a niche gain.
- **Only the table's characters (~100 KB):** smallest, but Chinese project and world names
  would show as boxes.
- **The system font at run time** (PingFang on macOS, Microsoft YaHei on Windows): adds
  nothing to the download, but their licences forbid bundling, the paths and formats (`.ttc`)
  differ per OS, and Linux has no fixed choice; behaviour would differ by platform.
- **Source Han Sans / other CJK fonts:** the same glyphs as Noto Sans CJK under the same
  licence but split into larger region files; Noto Sans SC is the per-region build.
