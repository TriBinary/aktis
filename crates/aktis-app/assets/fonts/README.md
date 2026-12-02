# Bundled fonts

All under the SIL Open Font License 1.1 (the `OFL-*.txt` files here). Compiled into the app
by `src/theme.rs` (ADR 0023); release packages copy the `OFL-*.txt` files to
`licenses/fonts/`. Source: the Google Fonts repository,
`github.com/google/fonts`, `ofl/` folder, as of 2026-12-02.

| File | Source file | Used for |
|---|---|---|
| `Inter-Variable.ttf` | `ofl/inter/Inter[opsz,wght].ttf`, unchanged | UI text (weights 400 and 600) |
| `JetBrainsMono-Variable.ttf` | `ofl/jetbrainsmono/JetBrainsMono[wght].ttf`, unchanged | Numbers, monospace |
| `GFSDidot-Regular-GreekLatin.ttf` | `ofl/gfsdidot/GFSDidot-Regular.ttf`, subset | The ΑΚΤΙΣ banner |

The banner font was made with fontTools 4.55.3: cut to Basic Latin, Latin-1, Greek and Greek
Extended, keeping every name record (copyright and licence included):

```sh
pyftsubset GFSDidot-Regular.ttf --unicodes="U+0020-007E,U+00A0-00FF,U+0370-03FF,U+1F00-1FFF" \
  --layout-features='*' --name-IDs='*' --name-languages='*' \
  --output-file=GFSDidot-Regular-GreekLatin.ttf
```
