use super::*;

fn input(codec: Codec) -> EncodeInput {
    EncodeInput {
        codec,
        quality: 18,
        fps: 30,
        size: [1920, 1080],
        pattern: PathBuf::from("/out/fly_frames/fly_%04d.png"),
        start_number: 31,
        frames: 300,
        output: PathBuf::from("/out/fly.mp4"),
        alpha: false,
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
        strings(&encode_args(&input(Codec::X264))),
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
        ..input(Codec::X265)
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
        ..input(Codec::ProresKs)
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

    // A transparent background (M12): ProRes 4444 with alpha.
    let alpha = strings(&encode_args(&EncodeInput {
        output: "/out/fly.mov".into(),
        alpha: true,
        ..input(Codec::ProresKs)
    }));
    let at = alpha.iter().position(|a| a == "-c:v").unwrap();
    assert_eq!(
        &alpha[at..at + 8],
        [
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
            "-alpha_bits",
            "16"
        ]
    );
}

#[test]
fn quality_is_clamped() {
    let args = strings(&encode_args(&EncodeInput {
        quality: 99,
        ..input(Codec::X264)
    }));
    let at = args.iter().position(|a| a == "-crf").unwrap();
    assert_eq!(args[at + 1], "51");
}

#[test]
fn system_encoders_get_a_bitrate() {
    let vt = strings(&encode_args(&input(Codec::H264VideoToolbox)));
    let at = vt.iter().position(|a| a == "-c:v").unwrap();
    assert_eq!(
        &vt[at..at + 10],
        [
            "-c:v",
            "h264_videotoolbox",
            "-b:v",
            "11084k",
            "-allow_sw",
            "1",
            "-profile:v",
            "high",
            "-pix_fmt",
            "yuv420p"
        ]
    );
    assert!(!vt.contains(&"-crf".to_owned()));
    assert!(vt.contains(&"+faststart".to_owned()));

    let hevc = strings(&encode_args(&input(Codec::HevcMediaFoundation)));
    let at = hevc.iter().position(|a| a == "-c:v").unwrap();
    assert_eq!(
        &hevc[at..at + 8],
        [
            "-c:v", "hevc_mf", "-b:v", "6651k", "-pix_fmt", "nv12", "-tag:v", "hvc1"
        ]
    );
    let hevc_vt = strings(&encode_args(&input(Codec::HevcVideoToolbox)));
    assert!(hevc_vt.contains(&"hvc1".to_owned()));
    let mf = strings(&encode_args(&input(Codec::H264MediaFoundation)));
    assert!(!mf.contains(&"hvc1".to_owned()));
}

#[test]
fn bitrate_follows_crf_size_and_codec() {
    // 1080p30 at CRF 23: 0.1 bit per pixel.
    assert_eq!(bitrate_kbps(23, [1920, 1080], 30, false), 6221);
    // 6 CRF steps lower doubles it; H.265 needs 60 %.
    assert_eq!(bitrate_kbps(17, [1920, 1080], 30, false), 12442);
    assert_eq!(bitrate_kbps(23, [1920, 1080], 30, true), 3732);
    // Twice the frames per second, twice the bits; CRF is clamped; never below 100k.
    assert_eq!(bitrate_kbps(23, [1920, 1080], 60, false), 12442);
    assert_eq!(
        bitrate_kbps(99, [1920, 1080], 30, false),
        bitrate_kbps(51, [1920, 1080], 30, false)
    );
    assert_eq!(bitrate_kbps(51, [16, 16], 1, false), 100);
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn codec_choice_prefers_x264_then_the_system_encoder() {
    let homebrew = names(&["libx264", "libx265", "h264_videotoolbox", "prores_ks"]);
    let bundled_mac = names(&["h264_videotoolbox", "hevc_videotoolbox", "prores_ks"]);
    let bundled_win = names(&["h264_mf", "hevc_mf", "prores_ks"]);
    use OutputFormat::*;
    assert_eq!(Codec::choose(Mp4H264, &homebrew), Some(Codec::X264));
    assert_eq!(Codec::choose(Mp4H265, &homebrew), Some(Codec::X265));
    assert_eq!(
        Codec::choose(Mp4H264, &bundled_mac),
        Some(Codec::H264VideoToolbox)
    );
    assert_eq!(
        Codec::choose(Mp4H265, &bundled_mac),
        Some(Codec::HevcVideoToolbox)
    );
    assert_eq!(
        Codec::choose(Mp4H264, &bundled_win),
        Some(Codec::H264MediaFoundation)
    );
    assert_eq!(
        Codec::choose(Mp4H265, &bundled_win),
        Some(Codec::HevcMediaFoundation)
    );
    assert_eq!(
        Codec::choose(MovProres, &bundled_win),
        Some(Codec::ProresKs)
    );
    assert_eq!(Codec::choose(Png, &homebrew), None);
    assert_eq!(Codec::choose(Mp4H265, &names(&["libx264"])), None);
}

#[test]
fn unavailable_formats_say_why() {
    let ffmpeg = Ffmpeg {
        path: "/x/ffmpeg".into(),
        version: "9.1".into(),
        encoders: names(&["h264_videotoolbox", "prores_ks"]),
    };
    let found = Ok(ffmpeg);
    let missing: Result<Ffmpeg, String> = Err("ffmpeg not found".into());
    assert_eq!(unavailable(&found, OutputFormat::Mp4H264, false), None);
    assert_eq!(unavailable(&found, OutputFormat::Png, false), None);
    assert_eq!(
        unavailable(&found, OutputFormat::Mp4H265, false),
        Some("Not in this ffmpeg")
    );
    assert_eq!(
        unavailable(&missing, OutputFormat::MovProres, false),
        Some("Needs ffmpeg")
    );
    assert_eq!(unavailable(&missing, OutputFormat::Png, false), None);
    // A transparent background: only PNG, EXR and ProRes keep the alpha.
    assert_eq!(
        unavailable(&found, OutputFormat::Mp4H264, true),
        Some("No transparency")
    );
    assert_eq!(unavailable(&found, OutputFormat::MovProres, true), None);
    assert_eq!(unavailable(&found, OutputFormat::Png, true), None);
}

#[test]
fn encoder_list() {
    let out = "Encoders:
 V..... = Video
 A..... = Audio
 ------
 V....D h264_videotoolbox    VideoToolbox H.264 Encoder (codec h264)
 VFS... prores_ks            Apple ProRes (iCodec Pro) (codec prores)
";
    assert_eq!(parse_encoders(out), ["h264_videotoolbox", "prores_ks"]);
    assert!(parse_encoders("").is_empty());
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
/// 64×36 sequence with each preset its encoders allow and decodes the result with ffmpeg.
/// `AKTIS_TEST_FFMPEG` picks the executable (e.g. the one scripts/build-ffmpeg.sh builds).
#[test]
fn encodes_a_short_sequence_with_each_preset() {
    let chosen = std::env::var_os("AKTIS_TEST_FFMPEG").map(PathBuf::from);
    let Ok(ffmpeg) = find(chosen.as_deref()) else {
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
        let Some(codec) = ffmpeg.codec(format) else {
            eprintln!("{format:?}: no encoder in this ffmpeg; skipping");
            continue;
        };
        let output = dir.join(format!("t_{format:?}.{}", format.extension()));
        let input = EncodeInput {
            codec,
            quality: format.default_quality(),
            fps: 30,
            size: [64, 36],
            pattern: frames.join("t_%04d.png"),
            start_number: 5,
            frames: 10,
            output: output.clone(),
            alpha: false,
        };
        let result = Encoder::spawn(&ffmpeg.path, &input).unwrap().wait();
        match result {
            Ok(()) => {}
            // Windows has an HEVC encoder only with a GPU that offers one or Microsoft's
            // HEVC extension (CI runners have neither).
            Err(e) if codec == Codec::HevcMediaFoundation => {
                eprintln!("{format:?}: no HEVC encoder on this machine; skipping ({e})");
                continue;
            }
            Err(e) => panic!("{format:?}: {e}"),
        }
        assert!(std::fs::metadata(&output).unwrap().len() > 0);
        // Decode it back and count the frames.
        let decoded = Command::new(&ffmpeg.path)
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-f", "framemd5", "-"])
            .output()
            .unwrap();
        assert!(
            decoded.status.success(),
            "{format:?} decodes: {}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        let count = String::from_utf8_lossy(&decoded.stdout)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .count();
        assert_eq!(count, 10, "{format:?}: 10 frames");
    }
    // A failing encode reports ffmpeg's message.
    let bad = EncodeInput {
        codec: Codec::ProresKs,
        quality: 18,
        fps: 30,
        size: [64, 36],
        pattern: frames.join("missing_%04d.png"),
        start_number: 1,
        frames: 3,
        output: dir.join("bad.mp4"),
        alpha: false,
    };
    let err = Encoder::spawn(&ffmpeg.path, &bad)
        .unwrap()
        .wait()
        .unwrap_err();
    assert!(err.starts_with("ffmpeg failed"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}
