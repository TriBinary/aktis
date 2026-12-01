//! Command-line arguments. Hand-parsed (no extra dependency); see `docs/subsystems/app.md`.

use std::path::PathBuf;

use anyhow::{Context, bail};

/// Default chunk radius around the centre.
pub const DEFAULT_RADIUS: i32 = 8;

/// Usage text printed for `--help` and on bad arguments.
pub const USAGE: &str = "\
Usage: aktis [--jar <client.jar> --world <save folder>] [--pack <path>]... [--radius <chunks>]
             [--center <x>,<z>] [--far-radius <chunks>] [--memory-budget <GB>]
             [--shaderpack <path>]

  --jar <path>      Minecraft client jar to read block assets from
  --pack <path>     resource pack (zip or folder) on top of the jar; repeat for more,
                    later packs win
  --world <path>    save folder to load (the one containing level.dat)
  --radius <n>      detail radius in chunks around the centre (default 8)
  --far-radius <n>  far-terrain radius in chunks, 0 = none (default: the Project panel's)
  --center <x>,<z>  block position to centre the selection on (default: world spawn)
  --memory-budget <GB>
                    memory a load may use; the radius shrinks to fit (default 0 = Auto,
                    half of the system RAM)
  --shaderpack <path>
                    render with this shader pack (zip or folder) for this run
  -h, --help        show this help
";

/// Parsed arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// Client jar with the vanilla assets.
    pub jar: Option<PathBuf>,
    /// Resource packs, lowest priority first (later `--pack` flags win).
    pub packs: Vec<PathBuf>,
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
}
