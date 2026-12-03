//! The player's saved position and look: `level.dat` `Data.Player` (single player), else the
//! newest `playerdata/*.dat` (a server's or a LAN world's players).

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::WorldError;

/// Where a saved player stands and looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    /// Feet position (`Pos`).
    pub position: glam::DVec3,
    /// Yaw in degrees (`Rotation[0]`): 0 looks south (+Z), 90 west (−X), as Aktis's camera.
    pub yaw: f32,
    /// Pitch in degrees (`Rotation[1]`): positive looks down, as Aktis's camera.
    pub pitch: f32,
    /// Dimension id, e.g. `minecraft:the_nether` (older saves' numbers are mapped).
    pub dimension: String,
}

impl Player {
    /// Eye height above the feet of a standing player.
    pub const EYE_HEIGHT: f64 = 1.62;

    /// The eye position.
    pub fn eye(&self) -> glam::DVec3 {
        self.position + glam::DVec3::Y * Self::EYE_HEIGHT
    }
}

/// Reads the player of the save at `root`: `level.dat`'s `Data.Player`, else the most
/// recently written `playerdata/*.dat`. `Ok(None)` when neither holds a player.
pub(crate) fn read(root: &Path) -> Result<Option<Player>, WorldError> {
    let level_dat = root.join("level.dat");
    let raw: RawLevel = decode(&level_dat)?;
    if let Some(p) = raw.data.player.and_then(RawPlayer::into_player) {
        return Ok(Some(p));
    }
    let Some(newest) = newest_player_file(&root.join("playerdata")) else {
        return Ok(None);
    };
    let raw: RawPlayer = decode(&newest)?;
    Ok(raw.into_player())
}

/// The newest `*.dat` in `dir` by modification time (not `*.dat_old`).
fn newest_player_file(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "dat"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()
        .map(|(_, p)| p)
}

fn decode<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, WorldError> {
    let mut nbt = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path)?).read_to_end(&mut nbt)?;
    fastnbt::from_bytes(&nbt).map_err(|e| WorldError::Nbt(path.display().to_string(), e))
}

#[derive(Deserialize)]
struct RawLevel {
    #[serde(rename = "Data")]
    data: RawData,
}

#[derive(Deserialize)]
struct RawData {
    #[serde(rename = "Player")]
    player: Option<RawPlayer>,
}

#[derive(Deserialize)]
struct RawPlayer {
    #[serde(rename = "Pos")]
    pos: Option<Vec<f64>>,
    #[serde(rename = "Rotation")]
    rotation: Option<Vec<f32>>,
    #[serde(rename = "Dimension")]
    dimension: Option<fastnbt::Value>,
}

impl RawPlayer {
    fn into_player(self) -> Option<Player> {
        let pos = self.pos.filter(|p| p.len() == 3)?;
        let rot = self
            .rotation
            .filter(|r| r.len() == 2)
            .unwrap_or(vec![0.0, 0.0]);
        // 1.16+: a string id; older: −1 Nether, 0 overworld, 1 End.
        let dimension = match self.dimension {
            Some(fastnbt::Value::String(s)) => s,
            Some(fastnbt::Value::Int(-1)) => "minecraft:the_nether".to_owned(),
            Some(fastnbt::Value::Int(1)) => "minecraft:the_end".to_owned(),
            _ => "minecraft:overworld".to_owned(),
        };
        Some(Player {
            position: glam::DVec3::new(pos[0], pos[1], pos[2]),
            yaw: rot[0],
            pitch: rot[1],
            dimension,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::tests::{compound, write_level_dat};
    use fastnbt::Value;
    use std::io::Write;

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("aktis-player-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn player(pos: [f64; 3], rot: [f32; 2], dim: Value) -> Value {
        compound(vec![
            (
                "Pos",
                Value::List(pos.iter().map(|&v| Value::Double(v)).collect()),
            ),
            (
                "Rotation",
                Value::List(rot.iter().map(|&v| Value::Float(v)).collect()),
            ),
            ("Dimension", dim),
        ])
    }

    #[test]
    fn reads_the_level_dat_player() {
        let dir = temp("level");
        write_level_dat(
            &dir,
            compound(vec![
                ("LevelName", Value::String("P".into())),
                (
                    "Player",
                    player(
                        [10.5, 64.0, -3.25],
                        [135.0, 20.0],
                        Value::String("minecraft:overworld".into()),
                    ),
                ),
            ]),
        );
        let p = read(&dir).unwrap().unwrap();
        assert_eq!(p.position, glam::DVec3::new(10.5, 64.0, -3.25));
        assert_eq!((p.yaw, p.pitch), (135.0, 20.0));
        assert_eq!(p.dimension, "minecraft:overworld");
        assert_eq!(p.eye().y, 65.62);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn falls_back_to_playerdata_and_old_dimension_numbers() {
        let dir = temp("playerdata");
        write_level_dat(
            &dir,
            compound(vec![("LevelName", Value::String("S".into()))]),
        );
        assert_eq!(read(&dir).unwrap(), None, "no player anywhere");
        std::fs::create_dir_all(dir.join("playerdata")).unwrap();
        let bytes =
            fastnbt::to_bytes(&player([1.0, 2.0, 3.0], [0.0, -10.0], Value::Int(-1))).unwrap();
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(dir.join("playerdata/0000-uuid.dat")).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(&bytes).unwrap();
        gz.finish().unwrap();
        std::fs::write(dir.join("playerdata/0000-uuid.dat_old"), b"ignored").unwrap();
        let p = read(&dir).unwrap().unwrap();
        assert_eq!(p.position, glam::DVec3::new(1.0, 2.0, 3.0));
        assert_eq!(p.pitch, -10.0);
        assert_eq!(p.dimension, "minecraft:the_nether");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
