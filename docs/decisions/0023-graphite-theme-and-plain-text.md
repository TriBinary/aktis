# 0023: The Graphite theme and plain UI text

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

The app used egui's default look: rounded widgets, group frames, a mode badge in two colours,
a separate menu bar and header, a Home sidebar, and long explanations under controls and in
tooltips. The maintainer asked for a full restyle, sharp, clean and plain, with the Greek
word ἀκτίς ("ray") as the banner on Home, and for all wording to be as short as possible,
now and in future work. Three directions were mocked up (Graphite, Paper, Instrument);
Graphite was chosen, with an all-capitals GFS Didot banner and a dark theme only. (A
lowercase Noto Serif Display banner was tried first and dropped.)

## Decision

- **One theme module.** `aktis-app/src/theme.rs` owns every colour (tokens such as `BG`,
  `PANEL`, `LINE`, `INK`, `DIM`, `ERROR`, `WARN`), the fonts, the type scale, the egui
  style and the shared widgets (`primary`, `segmented`, `tabs`, `nav_tab`, `section`,
  `rule`, `row`, `slider`). Screens don't pick colours or fonts of their own.
- **Graphite look.** Near-black panels, white as the only accent, square corners, 1 pt
  rules and outlines, no shadows. The main action of a screen is the one filled button.
  Dark only.
- **Bundled fonts, SIL OFL 1.1.** Inter (variable; weights 400 and 600 through egui 0.37's
  variation coordinates) for the UI, JetBrains Mono (variable, 400) for numbers, and GFS
  Didot cut to Basic Latin, Latin-1 and Greek (103 KB) for the banner. They
  live in `crates/aktis-app/assets/fonts/` with their licences and are compiled in with
  `include_bytes!`. Each font file carries its copyright and licence in its name table,
  which OFL accepts for fonts embedded in a binary; release packages also carry the
  licence texts in `licenses/fonts/`. egui's own fonts stay as fallbacks.
- **Banner.** ΑΚΤΙΣ: ἀκτίς in capitals, which by Greek convention drop the accent and the
  breathing. GFS Didot, spaced at 0.12 of the size; 96 pt on Home, 20 pt in the bar.
- **Layout.** Home has no sidebar: banner, Projects / Minecraft tabs, one action bar. The
  workspace's menu bar and header become one 38 pt bar. Panels are label/value rows with
  small dim section titles instead of headings and group frames.
- **Plain text.** Labels name things and don't explain them; sentence case; no trailing
  periods; tooltips only where a label can't say it, in a few words; notes in one line;
  numbers with units in the monospace face. The rules are in `docs/subsystems/app.md` →
  "UI text" and in `CLAUDE.md`, so future changes keep to them.

## Consequences

- The binary grows by about 1.1 MB (Inter is most of it).
- Restyling later is a change to one file; new screens get the look by using the shared
  widgets.
- Some explanations that lived in tooltips are gone from the UI; the docs keep them.
- A light theme would need a second token set; not planned.

## Alternatives considered

- **Paper** (light, cobalt accent, Commissioner) and **Instrument** (graphite grey, orange
  accent, wide-set thin banner): mocked up, not chosen.
- **GFS Didot** for the banner (in the Graphite mock-up): the maintainer preferred Noto
  Serif Display in lowercase.
- **Keeping egui's default fonts** (Ubuntu Light, Hack): no SemiBold weight, no display face
  for the banner, and a less even UI.
- **Rendering the banner as an image**: a font keeps it sharp at any scale and lets the bar
  reuse it small.
