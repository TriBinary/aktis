# Bundled fonts

All under the SIL Open Font License 1.1 (the `OFL-*.txt` files here). Compiled into the app
by `src/theme.rs` (ADR 0023); release packages copy the `OFL-*.txt` files to
`licenses/fonts/`. Source: the Google Fonts repository,
`github.com/google/fonts`, `ofl/` folder, as of 2026-12-02.

| File | Source file | Used for |
|---|---|---|
| `Inter-Variable.ttf` | `ofl/inter/Inter[opsz,wght].ttf`, unchanged | UI text (weights 400 and 600) |
| `JetBrainsMono-Variable.ttf` | `ofl/jetbrainsmono/JetBrainsMono[wght].ttf`, unchanged | Numbers, monospace |
| `NotoSerifDisplay-Light-GreekLatin.ttf` | `ofl/notoserifdisplay/NotoSerifDisplay[wdth,wght].ttf`, instanced and subset | The ἀκτίς banner |

The banner font was made with fontTools 4.55.3: a static Light instance, cut to Basic Latin,
Latin-1, Greek and Greek Extended, keeping every name record (copyright and licence
included):

```sh
fonttools varLib.instancer NotoSerifDisplay[wdth,wght].ttf wght=300 wdth=100 -o light.ttf
pyftsubset light.ttf --unicodes="U+0020-007E,U+00A0-00FF,U+0370-03FF,U+1F00-1FFF" \
  --layout-features='*' --name-IDs='*' --name-languages='*' \
  --output-file=NotoSerifDisplay-Light-GreekLatin.ttf
```
