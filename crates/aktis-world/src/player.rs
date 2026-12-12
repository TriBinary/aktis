//! The player's saved position and look: `level.dat` `Data.Player` (single player), else the
//! newest player file: `players/data/<uuid>.dat` (26.x) or `playerdata/<uuid>.dat` (older;
//! a server's or a LAN world's players). [`load_players`] reads every player for drawing
//! (M17).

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
/// recently written player file. `Ok(None)` when neither holds a player.
pub(crate) fn read(root: &Path) -> Result<Option<Player>, WorldError> {
    let level_dat = root.join("level.dat");
    let raw: RawLevel = decode(&level_dat)?;
    if let Some(p) = raw.data.player.and_then(RawPlayer::into_player) {
        return Ok(Some(p));
    }
    let Some(newest) = player_files(root)
        .into_iter()
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max()
        .map(|(_, p)| p)
    else {
        return Ok(None);
    };
    let raw: RawPlayer = decode(&newest)?;
    Ok(raw.into_player())
}

/// Every player file of the save: `*.dat` (not `*.dat_old`) in `players/data` (26.x) and
/// `playerdata` (older), sorted.
fn player_files(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [root.join("players").join("data"), root.join("playerdata")]
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dat"))
        .collect();
    out.sort();
    out
}

/// Every player of the save in dimension `dim` whose feet are inside `selection`, as
/// entities to draw: `level.dat`'s `Data.Player` and the player files, once per UUID.
/// Unreadable files are logged and skipped.
pub(crate) fn load_players(
    root: &Path,
    dim: crate::Dimension,
    selection: &crate::Selection,
) -> Vec<crate::Entity> {
    let mut nbts: Vec<(String, fastnbt::Value)> = Vec::new();
    let level_dat = root.join("level.dat");
    match decode::<fastnbt::Value>(&level_dat) {
        Ok(v) => {
            if let Some(p) = crate::entities::get(&v, &["Data"])
                .and_then(|d| crate::entities::get(d, &["Player"]))
            {
                nbts.push((level_dat.display().to_string(), p.clone()));
            }
        }
        Err(e) => log::warn!("{e}"),
    }
    for path in player_files(root) {
        match decode::<fastnbt::Value>(&path) {
            Ok(v) => nbts.push((path.display().to_string(), v)),
            Err(e) => log::warn!("player file: {e}"),
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (source, nbt) in nbts {
        let Some(raw) = fastnbt::from_value::<RawPlayer>(&nbt)
            .ok()
            .and_then(RawPlayer::into_player)
        else {
            log::warn!("{source}: no player position, skipped");
            continue;
        };
        let data = crate::living::player(&nbt);
        if data.id.is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        if raw.dimension != dim.id() || !selection.contains(raw.position.floor().as_ivec3()) {
            continue;
        }
        out.push(crate::Entity {
            id: "minecraft:player".to_owned(),
            pos: raw.position,
            rotation: [raw.yaw, raw.pitch],
            kind: crate::EntityKind::Player(data),
        });
    }
    log::info!("players: {} in the selection", out.len());
    out
}

pub(crate) fn decode<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, WorldError> {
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

    fn write_gz(path: &Path, v: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(path).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(&fastnbt::to_bytes(v).unwrap()).unwrap();
        gz.finish().unwrap();
    }

    #[test]
    fn reads_26_x_player_files_and_every_player() {
        let dir = temp("players");
        let uuid = |n: i32| Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 0, n]));
        let with_uuid = |p: Value, n: i32| {
            let Value::Compound(mut m) = p else { panic!() };
            m.insert("UUID".into(), uuid(n));
            Value::Compound(m)
        };
        let here = Value::String("minecraft:overworld".into());
        // level.dat holds player 1; its file again (once only), player 2 nearby, player 3
        // in the Nether and player 4 far away.
        write_level_dat(
            &dir,
            compound(vec![(
                "Player",
                with_uuid(player([1.0, 64.0, 1.0], [10.0, 0.0], here.clone()), 1),
            )]),
        );
        let file = |n: i32, pos: [f64; 3], dim: Value| {
            write_gz(
                &dir.join(format!("players/data/0000-{n}.dat")),
                &with_uuid(player(pos, [0.0, 0.0], dim), n),
            );
        };
        file(1, [1.0, 64.0, 1.0], here.clone());
        file(2, [5.5, 70.0, -3.5], here.clone());
        file(
            3,
            [0.0, 64.0, 0.0],
            Value::String("minecraft:the_nether".into()),
        );
        file(4, [5000.0, 64.0, 0.0], here);
        assert!(read(&dir).unwrap().is_some(), "26.x player files are found");
        let sel = crate::Selection::new(
            glam::IVec3::new(-16, -64, -16),
            glam::IVec3::new(15, 319, 15),
        );
        let players = load_players(&dir, crate::Dimension::Overworld, &sel);
        let ids: Vec<Option<u128>> = players
            .iter()
            .map(|e| match &e.kind {
                crate::EntityKind::Player(p) => p.id,
                _ => None,
            })
            .collect();
        assert_eq!(ids, [Some(1), Some(2)]);
        assert_eq!(players[0].rotation, [10.0, 0.0]);
        assert_eq!(players[1].pos, glam::DVec3::new(5.5, 70.0, -3.5));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
