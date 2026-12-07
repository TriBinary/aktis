use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aktis-viewpics-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn view(name: &str, picture: &str) -> View {
    View {
        name: name.to_owned(),
        picture: picture.to_owned(),
        ..View::default()
    }
}

/// A 2 × 2 RGBA image of one grey level.
fn pixels(level: u8) -> Vec<u8> {
    [level, level, level, 255].repeat(4)
}

#[test]
fn names_are_checked() {
    assert_eq!(number("views/0007.png"), Some(7));
    assert_eq!(number("views/12345.png"), Some(12345));
    assert_eq!(name(7), "views/0007.png");
    for bad in [
        "",
        "views/.png",
        "views/../0001.png",
        "lens/0001.png",
        "views/1a.png",
    ] {
        assert_eq!(number(bad), None, "{bad}");
    }
}

#[test]
fn pictures_are_shrunk_and_never_renamed() {
    let mut pics = ViewPictures::default();
    let big = [9u8, 9, 9, 255].repeat(512 * 256);
    let a = pics.add(&[], 512, 256, &big);
    assert_eq!(a, "views/0001.png");
    let p = pics.get(&a).unwrap();
    assert_eq!((p.width, p.height), (SIDE, SIDE / 2));
    // A view naming a higher number (from the file) pushes the next name past it.
    let views = [view("Gate", "views/0005.png")];
    assert_eq!(pics.add(&views, 2, 2, &pixels(1)), "views/0006.png");
    assert_eq!(pics.add(&views, 2, 2, &pixels(2)), "views/0007.png");
}

#[test]
fn save_writes_named_pictures_and_keeps_deleted_ones_for_undo() {
    let root = temp("save");
    let mut pics = ViewPictures::default();
    let a = pics.add(&[], 2, 2, &pixels(10));
    let b = pics.add(&[], 2, 2, &pixels(20));
    let views = vec![view("A", &a), view("B", &b)];
    pics.write(&root, &views).unwrap();
    assert!(root.join(&a).is_file() && root.join(&b).is_file());

    // B deleted and saved: its file goes, but undo can still show and save it.
    pics.write(&root, &views[..1]).unwrap();
    assert!(!root.join(&b).exists());
    assert_eq!(pics.get(&b).unwrap().rgba, pixels(20));
    pics.write(&root, &views).unwrap();
    assert!(root.join(&b).is_file(), "undone and saved again");

    // Reopened: pictures are read from the folder; new names follow the files.
    let mut opened = ViewPictures::default();
    opened.reset(Some(root.clone()));
    assert_eq!(opened.get(&a).unwrap().rgba, pixels(10));
    assert_eq!(opened.add(&[], 2, 2, &pixels(30)), "views/0003.png");
    assert!(opened.get("views/0099.png").is_none(), "missing file");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn save_as_copies_pictures_into_the_new_folder() {
    let old = temp("old");
    let new = temp("new");
    let mut pics = ViewPictures::default();
    let a = pics.add(&[], 2, 2, &pixels(40));
    let views = vec![view("A", &a)];
    pics.write(&old, &views).unwrap();

    // Opened fresh from the old folder (nothing in memory), then saved elsewhere.
    let mut opened = ViewPictures::default();
    opened.reset(Some(old.clone()));
    opened.write(&new, &views).unwrap();
    assert!(new.join(&a).is_file());
    assert!(old.join(&a).is_file(), "the old folder is left alone");
    // Unrelated files in views/ stay.
    std::fs::write(new.join("views/notes.txt"), "x").unwrap();
    opened.write(&new, &[]).unwrap();
    assert!(!new.join(&a).exists());
    assert!(new.join("views/notes.txt").exists());

    // Renamed on Home while open: pictures are read from the new name.
    opened.write(&new, &views).unwrap();
    let moved = temp("moved");
    std::fs::remove_dir(&moved).unwrap();
    std::fs::rename(&new, &moved).unwrap();
    let mut fresh = ViewPictures::default();
    fresh.reset(Some(new.clone()));
    fresh.moved(&new, &moved);
    assert_eq!(fresh.get(&a).unwrap().rgba, pixels(40));
    let _ = std::fs::remove_dir_all(&old);
    let _ = std::fs::remove_dir_all(&moved);
}
