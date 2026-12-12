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
| `NotoSansSC-Regular-GB2312.ttf` | `ofl/notosanssc/NotoSansSC[wght].ttf` (2026-12-10), weight 400, subset | Chinese text (M23 task 5, ADR 0053) |

The banner font was made with fontTools 4.55.3: cut to Basic Latin, Latin-1, Greek and Greek
Extended, keeping every name record (copyright and licence included):

```sh
pyftsubset GFSDidot-Regular.ttf --unicodes="U+0020-007E,U+00A0-00FF,U+0370-03FF,U+1F00-1FFF" \
  --layout-features='*' --name-IDs='*' --name-languages='*' \
  --output-file=GFSDidot-Regular-GreekLatin.ttf
```

The Chinese font was made with fontTools 4.69.1 (ADR 0053): pinned to weight 400, then cut
to GB2312, every character in `src/strings/zh_hans.rs`, ASCII, CJK punctuation
(`U+3000–303F`) and full-width forms (`U+FF00–FFEF`), keeping every name record. Make it
again whenever the Chinese table gains a character outside GB2312 (the test
`theme::tests::the_chinese_table_has_every_glyph` says so):

```sh
fonttools varLib.instancer 'NotoSansSC[wght].ttf' wght=400 -o NotoSansSC-400.ttf
python3 - zh_hans.rs chars.txt <<'PY'
import sys
chars = set(open(sys.argv[1], encoding="utf-8").read())
for hi in range(0xA1, 0xF8):
    for lo in range(0xA1, 0xFF):
        try:
            chars.update(bytes([hi, lo]).decode("gb2312"))
        except UnicodeDecodeError:
            pass
chars.update(map(chr, [*range(0x20, 0x7F), *range(0x3000, 0x3040), *range(0xFF00, 0xFFF0)]))
open(sys.argv[2], "w", encoding="utf-8").write("".join(sorted(c for c in chars if ord(c) >= 0x20)))
PY
pyftsubset NotoSansSC-400.ttf --text-file=chars.txt --layout-features='*' \
  --name-IDs='*' --name-languages='*' --output-file=NotoSansSC-Regular-GB2312.ttf
```
