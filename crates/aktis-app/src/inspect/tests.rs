use super::*;
use aktis_world::{BlockState, Selection};
use glam::Vec3;

/// Oak stairs at (0, 64, 10) in a desert section, stone at (3, 64, 10).
fn grid() -> BlockGrid {
    let mut grid = BlockGrid::new(Selection::new(
        IVec3::new(-16, 48, -16),
        IVec3::new(31, 95, 31),
    ));
    let stairs = grid
        .states_mut()
        .intern(
            BlockState::new("minecraft:oak_stairs")
                .with("half", "bottom")
                .with("facing", "north"),
        )
        .unwrap();
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(IVec3::new(0, 64, 10), stairs);
    grid.set(IVec3::new(3, 64, 10), stone);
    grid.biome_map_mut()
        .fill(IVec3::new(0, 4, 0), "minecraft:desert");
    grid
}

fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.5, 64.5, 0.5),
        yaw: 0.0, // south, +z
        pitch: 0.0,
        ..Camera::default()
    }
}

#[test]
fn the_centre_pixel_picks_the_block_ahead() {
    let g = grid();
    let pos = pick_block(&g, &camera(), (200, 100), Vec2::new(100.0, 50.0));
    assert_eq!(pos, Some(IVec3::new(0, 64, 10)));
    let i = info(&g, pos.unwrap());
    assert_eq!(i.name, "minecraft:oak_stairs");
    assert_eq!(
        i.properties,
        [
            ("facing".to_owned(), "north".to_owned()),
            ("half".to_owned(), "bottom".to_owned())
        ]
    );
    assert_eq!(i.biome.as_deref(), Some("minecraft:desert"));
    // The sky picks nothing; a block outside the biome-less sections has no biome.
    let up = Camera {
        pitch: -80.0,
        ..camera()
    };
    assert_eq!(
        pick_block(&g, &up, (200, 100), Vec2::new(100.0, 50.0)),
        None
    );
    assert_eq!(info(&g, IVec3::new(20, 64, 20)).biome, None);
}

#[test]
fn the_winning_override_opens_or_one_is_added() {
    let mut tags = BlockTags::default();
    tags.add(
        "minecraft:stairs",
        br#"{"values": ["minecraft:oak_stairs"]}"#,
    );
    let parse = |t: &str| MaterialOverride::new(MaterialTarget::parse(t).unwrap());
    let mut list = vec![parse("#minecraft:stairs"), parse("minecraft:glass")];
    assert_eq!(override_for("minecraft:oak_stairs", &list, &tags), Some(0));
    assert_eq!(override_for("minecraft:stone", &list, &tags), None);
    // A block override beats the tag.
    list.push(parse("minecraft:oak_stairs"));
    assert_eq!(
        edit_target("minecraft:oak_stairs", &mut list, &tags),
        Some(2)
    );
    assert_eq!(list.len(), 3, "nothing added");
    // Stone has none: one is added at the end.
    assert_eq!(edit_target("minecraft:stone", &mut list, &tags), Some(3));
    assert_eq!(
        list[3].target,
        MaterialTarget::Block("minecraft:stone".to_owned())
    );
    // A full list adds nothing.
    let mut full: Vec<_> = (0..aktis_scene::material::MAX_MATERIALS)
        .map(|i| parse(&format!("minecraft:block_{i}")))
        .collect();
    assert_eq!(edit_target("minecraft:dirt", &mut full, &tags), None);
    assert_eq!(full.len(), aktis_scene::material::MAX_MATERIALS);
}
