# 0041: Shader-pack option values are applied by rewriting source lines and saved per pack file name in the project

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

M19 task 1 lets the user change a shader pack's options (its `#define` and `const` lines,
grouped into screens by `shaders.properties`). M19 answers 1 and 3–7 (maintainer,
2026-12-06) set the behaviour. Two choices are hard to change later: how a value reaches
the compiled programs, and how projects store the values.

## Decision

- **Applying values:** `ShaderPack::set_option_values` cleans the values
  (`OptionSet::clean`: known options, valid values, only those that differ from the
  defaults). Then it rewrites every scanned source file that declares a changed option, as
  OptiFine and Iris edit a pack. An on/off `#define` gains or loses its leading `//`. A
  value `#define` or `const` gets its new value in place, and the rest of the line is kept.
  `ShaderPack::text` serves the rewritten files, so compiling, includes and `const`
  directives see the values with no other change. `shaders.properties` is read again with
  the new macros, so program enables, custom textures, screens and profiles follow. The
  rewrite applies only to lines that the discovery rules count as declarations; lines
  dropped as ambiguous are left as they are.
- **Project file:** `[engine.shader_options."<pack file name>"]` holds `NAME = "value"`
  for the options that differ from the defaults (`"true"`/`"false"` for on/off options,
  the same text as Iris's `shaderpacks/<pack>.txt`). The key is the file or folder name, not
  the path, so a project still finds its values on another machine and in another
  instance. Every pack's table is kept when another pack is chosen. A table, even an empty
  one, means the project has used that pack. The format number is unchanged; files without
  the table use the defaults.
- **Seeding:** the first time a project uses a pack (no table yet), the app reads Iris's
  `<pack path>.txt` next to the pack, if it exists, as the starting values. Aktis never
  writes that file.
- **Rebuilds:** option values are part of the shader-pack build key. A change compiles the
  pack again (no reuse of compiled programs) 0.5 s after the last edit; the old image stays
  until the new build is ready. Queue jobs and `aktis render` use the values in their
  project file.

## Consequences

- The pack's own `#if`/`#ifdef` logic decides what changes, exactly as in the game, so
  options behave as their authors meant, including ones read only by `shaders.properties`.
- One option change recompiles the whole pack (about 0.5–2 s for BSL or Complementary).
  Recompiling only the programs that include a changed file would be faster, but needs
  include tracking per program.
- Two different packs with the same file name (say, two `shaders.zip`) share one table.
  Values that don't apply to a pack are dropped on load, so the worst case is the wrong
  values, not a failure.
- Values for options a pack no longer has (after a pack update) are ignored when it loads
  and dropped from the table at the next edit.

## Alternatives considered

- **Injecting `#define`s before each program instead of rewriting:** `//#define X` lines
  turned on, value changes to an existing `#define` and `const` options can't be expressed
  without editing the line; packs would see both the old and new definitions.
- **Keying by pack path:** breaks when a project moves to another machine, or when the
  pack sits in another instance's `shaderpacks/`.
- **Saving the values per instance with the app, like the pack choice:** a project
  wouldn't render the same way when reopened or queued, and the queue needs the values with
  the job.
- **Writing Iris's `.txt` back:** that would change the user's in-game settings behind
  their back.
