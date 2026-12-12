//! Command-line arguments. Hand-parsed (no extra dependency); see `docs/subsystems/app.md`.
//! `aktis [flags]` opens the window; `aktis render <project> [flags]` renders without one
//! (M15 task 11, [`RenderArgs`], run by [`crate::headless`]).

use std::path::PathBuf;

use anyhow::{Context, bail};

/// Default chunk radius around the centre.
pub const DEFAULT_RADIUS: i32 = 8;

/// Usage text printed for `--help` and on bad arguments.
pub const USAGE: &str = "\
Usage: aktis [--jar <client.jar> --world <save folder>] [--mod <jar>]... [--pack <path>]...
             [--radius <chunks>]
             [--center <x>,<z>] [--far-radius <chunks>] [--memory-budget <GB>]
             [--shaderpack <path>]

  --jar <path>      Minecraft client jar to read block assets from
  --mod <path>      mod jar whose assets go between the jar and the packs; repeat for
                    more, later mods win
  --pack <path>     resource pack (zip or folder) on top of the jar; repeat for more,
                    later packs win
  --world <path>    save folder to load (the one containing level.dat), or a
                    structure file (.nbt, .schem, .litematic)
  --radius <n>      detail radius in chunks around the centre (default 8)
  --far-radius <n>  far-terrain radius in chunks, 0 = none (default: the Project panel's)
  --center <x>,<z>  block position to centre the selection on (default: world spawn)
  --memory-budget <GB>
                    memory a load may use; the radius shrinks to fit (default 0 = Auto,
                    half of the system RAM)
  --shaderpack <path>
                    render with this shader pack (zip or folder) for this run
  -h, --help        show this help

       aktis render <project> [options]   render without a window; see aktis render --help
";

/// Usage text of `aktis render`.
pub const RENDER_USAGE: &str = "\
Usage: aktis render <project> [--spp <n>] [--out <file>] [--set <key>=<value>]...
                    [--frames <a>-<b>] [--seed-offset <n>] [--dump <file>]
       aktis render <project> --queue
       aktis render <project> --merge <a.dump> <b.dump>... --out <file> [--dump <file>]

Renders a project (its folder or project file) without a window. An Image project adds a
render to its history (renders/); a Video project renders its animation to its Deliver
destination (a video through ffmpeg). Progress goes to stderr.

  --spp <n>         path tracer: samples per pixel (with adaptive sampling the most)
  --out <file>      write here instead; the extension picks the format (.png, .jpg,
                    .exr; Video projects also .mp4 and .mov, an image extension writing
                    <stem>_0001.png… next to it)
  --set <key>=<value>
                    change a project setting for this run: a dotted path into the project
                    file and a TOML value (a bare word is a string), e.g.
                    --set camera.yaw=90 --set engine.kind=PathTracer; repeat for more
  --frames <a>-<b>  Video projects: only frames a to b (numbered from 1, as in the files)
  --seed-offset <n> path tracer: first sample index, so renders of one image on several
                    machines trace different samples and their dumps merge
  --dump <file>     path tracer, one frame: keep the finished render's dump here
  --queue           run the project's waiting render-queue jobs instead
  --merge <files>   sum the render dumps of one image (different seed offsets) and save
                    the image to --out (and the summed dump to --dump); no GPU needed
  -h, --help        show this help

Exit codes: 0 done, 1 failed, 2 bad arguments.
";

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Open the window.
    Window(Args),
    /// `aktis render`.
    Render(RenderArgs),
}

impl Command {
    /// Parses arguments (without the program name): `render` first selects
    /// [`RenderArgs`], anything else is [`Args`].
    pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut args = args.into_iter().peekable();
        if args.peek().is_some_and(|a| a == "render") {
            args.next();
            return Ok(Self::Render(RenderArgs::parse(args)?));
        }
        Ok(Self::Window(Args::parse(args)?))
    }
}

/// `aktis render` arguments.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenderArgs {
    /// The project folder or file.
    pub project: PathBuf,
    /// Samples per pixel.
    pub spp: Option<u32>,
    /// Output file.
    pub out: Option<PathBuf>,
    /// `--set` edits, in order: dotted key and TOML value text.
    pub sets: Vec<(String, String)>,
    /// Frames, 0-based, end exclusive (`--frames 1-10` is `0..10`).
    pub frames: Option<std::ops::Range<u32>>,
    /// Run the waiting queue jobs.
    pub queue: bool,
    /// First sample index.
    pub seed_offset: u32,
    /// Keep the dump here.
    pub dump: Option<PathBuf>,
    /// Dumps to merge.
    pub merge: Vec<PathBuf>,
    /// `--help` was given.
    pub help: bool,
}

impl RenderArgs {
    /// Parses the arguments after `render`.
    pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut out = Self::default();
        let mut project = None;
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .with_context(|| format!("{name} needs a value"))
            };
            let number = |name: &str, v: String| -> anyhow::Result<u32> {
                v.parse()
                    .with_context(|| format!("{name}: not a whole number: {v}"))
            };
            match flag.as_str() {
                "-h" | "--help" => out.help = true,
                "--spp" => {
                    let n = number("--spp", value("--spp")?)?;
                    if n == 0 {
                        bail!("--spp: at least 1");
                    }
                    out.spp = Some(n);
                }
                "--out" => out.out = Some(value("--out")?.into()),
                "--dump" => out.dump = Some(value("--dump")?.into()),
                "--seed-offset" => {
                    out.seed_offset = number("--seed-offset", value("--seed-offset")?)?;
                }
                "--queue" => out.queue = true,
                "--set" => {
                    // `--set=a.b=1` arrives split at the first `=`: put it back together.
                    let v = match &inline {
                        Some(v) => v.clone(),
                        None => value("--set")?,
                    };
                    let (key, val) = v
                        .split_once('=')
                        .filter(|(k, _)| !k.trim().is_empty())
                        .with_context(|| format!("--set: expected <key>=<value>, got {v}"))?;
                    out.sets
                        .push((key.trim().to_owned(), val.trim().to_owned()));
                }
                "--frames" => {
                    let v = value("--frames")?;
                    out.frames = Some(parse_frames(&v).with_context(|| {
                        format!("--frames: expected <a>-<b> or <a>, numbered from 1: {v}")
                    })?);
                }
                "--merge" => {
                    if inline.is_some() {
                        bail!("--merge takes the dump files after it, separated by spaces");
                    }
                    while let Some(next) = args.next_if(|a| !a.starts_with("--")) {
                        out.merge.push(next.into());
                    }
                    if out.merge.is_empty() {
                        bail!("--merge needs dump files");
                    }
                }
                other if other.starts_with('-') => bail!("unknown argument: {other}"),
                other => {
                    if project.is_some() {
                        bail!("more than one project: {other}");
                    }
                    project = Some(PathBuf::from(other));
                }
            }
        }
        if out.help {
            return Ok(out);
        }
        out.project = project.context("render needs a project folder or file")?;
        if !out.merge.is_empty() {
            if out.out.is_none() {
                bail!("--merge needs --out");
            }
            if out.queue || out.spp.is_some() || !out.sets.is_empty() || out.frames.is_some() {
                bail!("--merge takes only --out and --dump");
            }
        }
        if out.queue
            && (out.out.is_some()
                || out.spp.is_some()
                || !out.sets.is_empty()
                || out.frames.is_some()
                || out.dump.is_some()
                || out.seed_offset != 0)
        {
            bail!("--queue renders the queue's jobs as they are: no other options");
        }
        if out.dump.is_some() && out.frames.as_ref().is_some_and(|f| f.len() != 1) {
            bail!("--dump is for one frame");
        }
        Ok(out)
    }
}

/// `a-b` or `a` (numbered from 1, inclusive) as 0-based frames, end exclusive.
fn parse_frames(v: &str) -> Option<std::ops::Range<u32>> {
    let (a, b) = v.split_once('-').unwrap_or((v, v));
    let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a >= 1 && b >= a).then(|| a - 1..b)
}

/// Parsed arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// Client jar with the vanilla assets.
    pub jar: Option<PathBuf>,
    /// Resource packs, lowest priority first (later `--pack` flags win).
    pub packs: Vec<PathBuf>,
    /// Mod jars, lowest priority first (later `--mod` flags win; M18 task 6).
    pub mods: Vec<PathBuf>,
    /// Save folder.
    pub world: Option<PathBuf>,
    /// Chunk radius around the centre.
    pub radius: i32,
    /// Selection centre (block x, z); `None` = world spawn.
    pub center: Option<(i32, i32)>,
    /// Far-terrain radius in chunks; `None` = the Project panel's.
    pub far_radius: Option<i32>,
    /// Memory budget in GB (0 = Auto); `None` = the Project panel's.
    pub memory_budget_gb: Option<u32>,
    /// Shader pack to render with for this run (selects the Shader Pack engine).
    pub shaderpack: Option<PathBuf>,
    /// `--help` was given.
    pub help: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            jar: None,
            packs: Vec::new(),
            mods: Vec::new(),
            world: None,
            radius: DEFAULT_RADIUS,
            center: None,
            far_radius: None,
            memory_budget_gb: None,
            shaderpack: None,
            help: false,
        }
    }
}

impl Args {
    /// Parses arguments (without the program name).
    pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut out = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .with_context(|| format!("{name} needs a value"))
            };
            match flag.as_str() {
                "-h" | "--help" => out.help = true,
                "--jar" => out.jar = Some(value("--jar")?.into()),
                "--world" => out.world = Some(value("--world")?.into()),
                "--pack" => out.packs.push(value("--pack")?.into()),
                "--mod" => out.mods.push(value("--mod")?.into()),
                "--shaderpack" => out.shaderpack = Some(value("--shaderpack")?.into()),
                "--radius" => {
                    let v = value("--radius")?;
                    out.radius = v
                        .parse()
                        .ok()
                        .filter(|r| *r >= 0)
                        .with_context(|| format!("--radius: not a chunk count: {v}"))?;
                }
                "--far-radius" => {
                    let v = value("--far-radius")?;
                    out.far_radius = Some(
                        v.parse()
                            .ok()
                            .filter(|r| (0..=crate::project::MAX_FAR_RADIUS).contains(r))
                            .with_context(|| {
                                format!("--far-radius: not a chunk count from 0 to 512: {v}")
                            })?,
                    );
                }
                "--memory-budget" => {
                    let v = value("--memory-budget")?;
                    out.memory_budget_gb = Some(
                        v.parse()
                            .ok()
                            .filter(|gb| *gb <= crate::budget::MAX_BUDGET_GB)
                            .with_context(|| {
                                format!("--memory-budget: not a whole number of GB: {v}")
                            })?,
                    );
                }
                "--center" => {
                    let v = value("--center")?;
                    out.center = Some(parse_center(&v).with_context(|| {
                        format!("--center: expected <x>,<z> block coordinates, got {v}")
                    })?);
                }
                other => bail!("unknown argument: {other}"),
            }
        }
        if !out.packs.is_empty() && out.jar.is_none() {
            bail!("--pack needs --jar and --world");
        }
        if !out.mods.is_empty() && out.jar.is_none() {
            bail!("--mod needs --jar and --world");
        }
        if out.jar.is_some() != out.world.is_some() {
            bail!("--jar and --world must be given together");
        }
        Ok(out)
    }
}

fn parse_center(v: &str) -> Option<(i32, i32)> {
    let (x, z) = v.split_once(',')?;
    Some((x.trim().parse().ok()?, z.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Args> {
        Args::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments_is_default() {
        assert_eq!(parse(&[]).unwrap(), Args::default());
    }

    #[test]
    fn parses_all_flags() {
        let a = parse(&[
            "--jar",
            "/a/client.jar",
            "--world=/b/Test",
            "--radius",
            "4",
            "--center=-480,320",
            "--memory-budget",
            "16",
            "--far-radius=128",
        ])
        .unwrap();
        assert_eq!(a.far_radius, Some(128));
        assert_eq!(a.memory_budget_gb, Some(16));
        assert_eq!(a.jar, Some(PathBuf::from("/a/client.jar")));
        assert_eq!(a.world, Some(PathBuf::from("/b/Test")));
        assert_eq!(a.radius, 4);
        assert_eq!(a.center, Some((-480, 320)));
        assert!(a.packs.is_empty());
    }

    #[test]
    fn packs_keep_their_order() {
        let a = parse(&[
            "--pack",
            "/p/low.zip",
            "--jar=j",
            "--world=w",
            "--pack=/p/high",
        ])
        .unwrap();
        assert_eq!(
            a.packs,
            [PathBuf::from("/p/low.zip"), PathBuf::from("/p/high")]
        );
        assert!(parse(&["--pack", "/p/x.zip"]).is_err());
        let m = parse(&[
            "--jar=j",
            "--world=w",
            "--mod",
            "/m/a.jar",
            "--mod=/m/b.jar",
        ])
        .unwrap();
        assert_eq!(
            m.mods,
            [PathBuf::from("/m/a.jar"), PathBuf::from("/m/b.jar")]
        );
        assert!(parse(&["--mod", "/m/a.jar"]).is_err());
        assert!(parse(&["--jar", "j", "--world", "w", "--pack"]).is_err());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&["--radius", "-1", "--jar", "a", "--world", "b"]).is_err());
        assert!(parse(&["--center", "1"]).is_err());
        assert!(parse(&["--jar", "a"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--world"]).is_err());
        assert!(parse(&["--memory-budget", "lots"]).is_err());
        assert!(parse(&["--far-radius", "513"]).is_err());
        assert!(parse(&["--far-radius", "-1"]).is_err());
        assert!(parse(&["--memory-budget", "-4"]).is_err());
        assert!(parse(&["--memory-budget=99999"]).is_err());
        assert_eq!(
            parse(&["--memory-budget=0"]).unwrap().memory_budget_gb,
            Some(0)
        );
    }

    #[test]
    fn shader_pack_works_alone_or_with_a_world() {
        let a = parse(&["--shaderpack", "/s/BSL.zip"]).unwrap();
        assert_eq!(a.shaderpack, Some(PathBuf::from("/s/BSL.zip")));
        assert!(a.jar.is_none());
        let a = parse(&["--jar=j", "--world=w", "--shaderpack=/s/pack"]).unwrap();
        assert_eq!(a.shaderpack, Some(PathBuf::from("/s/pack")));
        assert!(parse(&["--shaderpack"]).is_err());
    }

    #[test]
    fn help_flag() {
        assert!(parse(&["-h"]).unwrap().help);
    }

    fn render(args: &[&str]) -> anyhow::Result<RenderArgs> {
        match Command::parse(
            std::iter::once("render")
                .chain(args.iter().copied())
                .map(String::from),
        )? {
            Command::Render(r) => Ok(r),
            Command::Window(_) => unreachable!(),
        }
    }

    #[test]
    fn render_subcommand_parses_its_flags() {
        assert!(matches!(
            Command::parse(["--radius".to_owned(), "2".to_owned()]),
            Err(_) | Ok(Command::Window(_))
        ));
        let r = render(&[
            "/p/Shot",
            "--spp",
            "512",
            "--out=/o/a.exr",
            "--set",
            "camera.yaw=90",
            "--set=engine.kind=PathTracer",
            "--frames",
            "3-5",
            "--seed-offset",
            "1000",
        ])
        .unwrap();
        assert_eq!(r.project, PathBuf::from("/p/Shot"));
        assert_eq!(r.spp, Some(512));
        assert_eq!(r.out, Some(PathBuf::from("/o/a.exr")));
        assert_eq!(
            r.sets,
            [
                ("camera.yaw".to_owned(), "90".to_owned()),
                ("engine.kind".to_owned(), "PathTracer".to_owned())
            ]
        );
        assert_eq!(r.frames, Some(2..5));
        assert_eq!(r.seed_offset, 1000);
        assert_eq!(render(&["p", "--frames", "7"]).unwrap().frames, Some(6..7));
        let m = render(&["p", "--merge", "a.dump", "b.dump", "--out", "x.png"]).unwrap();
        assert_eq!(m.merge, [PathBuf::from("a.dump"), PathBuf::from("b.dump")]);
        assert!(render(&["p", "--queue"]).unwrap().queue);
        assert!(render(&["--help"]).unwrap().help);
    }

    #[test]
    fn render_subcommand_rejects_bad_input() {
        assert!(render(&[]).is_err(), "no project");
        assert!(render(&["a", "b"]).is_err());
        assert!(render(&["p", "--spp", "0"]).is_err());
        assert!(render(&["p", "--spp", "lots"]).is_err());
        assert!(render(&["p", "--set", "novalue"]).is_err());
        assert!(render(&["p", "--frames", "0-3"]).is_err());
        assert!(render(&["p", "--frames", "5-3"]).is_err());
        assert!(render(&["p", "--merge", "--out", "x.png"]).is_err());
        assert!(render(&["p", "--merge", "a.dump"]).is_err(), "needs --out");
        assert!(render(&["p", "--queue", "--spp", "4"]).is_err());
        assert!(render(&["p", "--frames", "1-3", "--dump", "d.dump"]).is_err());
        assert!(render(&["p", "--bogus"]).is_err());
    }
}
