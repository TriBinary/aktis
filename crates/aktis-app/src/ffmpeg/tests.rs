use super::*;

fn input(format: OutputFormat) -> EncodeInput {
    EncodeInput {
        format,
        quality: 18,
        fps: 30,
        pattern: PathBuf::from("/out/fly_frames/fly_%04d.png"),
        start_number: 31,
        frames: 300,
        output: PathBuf::from("/out/fly.mp4"),
    }
}

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn h264_arguments() {
    assert_eq!(
        strings(&encode_args(&input(OutputFormat::Mp4H264))),
        [
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-loglevel",
            "warning",
            "-y",
            "-framerate",
            "30",
            "-start_number",
            "31",
            "-i",
            "/out/fly_frames/fly_%04d.png",
            "-frames:v",
            "300",
            "-c:v",
            "libx264",
            "-crf",
            "18",
            "-preset",
            "slow",
            "-pix_fmt",
            "yuv420p",
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-movflags",
            "+faststart",
            "/out/fly.mp4",
        ]
    );
}

#[test]
fn h265_and_prores_presets() {
    let h265 = strings(&encode_args(&EncodeInput {
        quality: 22,
        ..input(OutputFormat::Mp4H265)
    }));
    let at = h265.iter().position(|a| a == "-c:v").unwrap();
    assert_eq!(
        &h265[at..at + 10],
        [
            "-c:v", "libx265", "-crf", "22", "-preset", "medium", "-pix_fmt", "yuv420p", "-tag:v",
            "hvc1"
        ]
    );
    assert!(h265.contains(&"+faststart".to_owned()));

    let prores = strings(&encode_args(&EncodeInput {
        output: "/out/fly.mov".into(),
        ..input(OutputFormat::MovProres)
    }));
    let at = prores.iter().position(|a| a == "-c:v").unwrap();
    assert_eq!(
        &prores[at..at + 6],
        [
            "-c:v",
            "prores_ks",
            "-profile:v",
            "3",
            "-pix_fmt",
            "yuv422p10le"
        ]
    );
    assert!(!prores.contains(&"-crf".to_owned()), "ProRes has no CRF");
    assert!(!prores.contains(&"-movflags".to_owned()));
    assert!(prores.contains(&"bt709".to_owned()));
    assert_eq!(prores.last().unwrap(), "/out/fly.mov");
}

#[test]
fn quality_is_clamped() {
    let args = strings(&encode_args(&EncodeInput {
        quality: 99,
        ..input(OutputFormat::Mp4H264)
    }));
    let at = args.iter().position(|a| a == "-crf").unwrap();
    assert_eq!(args[at + 1], "51");
}

#[test]
fn candidates_search_path_then_install_folders() {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let path = OsString::from(format!("/a{sep}/b{sep}/a"));
    let mac = candidates(Some(&path), false, None, None);
    assert_eq!(
        mac,
        [
            "/a/ffmpeg",
            "/b/ffmpeg",
            "/opt/homebrew/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/opt/local/bin/ffmpeg",
            "/usr/bin/ffmpeg",
        ]
        .map(PathBuf::from),
        "PATH first (no duplicates), then the usual folders"
    );
    let win = candidates(
        None,
        true,
        Some(Path::new("/home/u")),
        Some(Path::new("/local")),
    );
    assert_eq!(
        win,
        [
            PathBuf::from("/local/Microsoft/WinGet/Links/ffmpeg.exe"),
            PathBuf::from("/home/u/scoop/shims/ffmpeg.exe"),
            PathBuf::from(r"C:\ffmpeg\bin").join("ffmpeg.exe"),
        ]
    );
}

#[test]
fn version_line() {
    assert_eq!(
        parse_version(
            "ffmpeg version 9.1 Copyright (c) 2000-2026 the FFmpeg developers\nbuilt with"
        ),
        Some("9.1".into())
    );
    assert_eq!(
        parse_version("ffmpeg version n7.0-12-gabc Copyright"),
        Some("n7.0-12-gabc".into())
    );
    assert_eq!(parse_version("ffprobe version 9.1"), None);
    assert_eq!(parse_version(""), None);
    assert!(probe(Path::new("/no/such/ffmpeg")).is_err());
}

/// Runs whenever ffmpeg can be found (skips otherwise, e.g. on CI): encodes a 10-frame
/// 64×36 sequence with each preset and decodes the result with ffmpeg.
#[test]
fn encodes_a_short_sequence_with_each_preset() {
    let Ok(ffmpeg) = find(None) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    eprintln!("ffmpeg {} at {}", ffmpeg.version, ffmpeg.path.display());
    let dir = std::env::temp_dir().join(format!("aktis-ffmpeg-{}", std::process::id()));
    let frames = dir.join("t_frames");
    std::fs::create_dir_all(&frames).unwrap();
    for n in 5..15u32 {
        let rgba: Vec<u8> = (0..64 * 36)
            .flat_map(|i| [(i % 64 * 4) as u8, (n * 20) as u8, 128, 255])
            .collect();
        aktis_render::export::write_png(&frames.join(format!("t_{n:04}.png")), 64, 36, &rgba)
            .unwrap();
    }
    // A leftover frame past the range must not be encoded.
    std::fs::copy(frames.join("t_0005.png"), frames.join("t_0015.png")).unwrap();
    for format in [
        OutputFormat::Mp4H264,
        OutputFormat::Mp4H265,
        OutputFormat::MovProres,
    ] {
        let output = dir.join(format!("t_{format:?}.{}", format.extension()));
        let input = EncodeInput {
            format,
            quality: format.default_quality(),
            fps: 30,
            pattern: frames.join("t_%04d.png"),
            start_number: 5,
            frames: 10,
            output: output.clone(),
        };
        Encoder::spawn(&ffmpeg.path, &input)
            .unwrap()
            .wait()
            .unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert!(std::fs::metadata(&output).unwrap().len() > 0);
        // Decode it back and count the frames.
        let decoded = Command::new(&ffmpeg.path)
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-f", "framemd5", "-"])
            .output()
            .unwrap();
        assert!(decoded.status.success(), "{format:?} decodes");
        let count = String::from_utf8_lossy(&decoded.stdout)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .count();
        assert_eq!(count, 10, "{format:?}: 10 frames");
    }
    // A failing encode reports ffmpeg's message.
    let bad = EncodeInput {
        format: OutputFormat::Mp4H264,
        quality: 18,
        fps: 30,
        pattern: frames.join("missing_%04d.png"),
        start_number: 1,
        frames: 3,
        output: dir.join("bad.mp4"),
    };
    let err = Encoder::spawn(&ffmpeg.path, &bad)
        .unwrap()
        .wait()
        .unwrap_err();
    assert!(err.starts_with("ffmpeg failed"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}
