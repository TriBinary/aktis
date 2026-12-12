use std::path::PathBuf;

use super::*;

fn project() -> ProjectFile {
    let mut p = ProjectFile::default();
    p.scene.sun.altitude = 30.0;
    p.timeline.in_point = 1.0;
    p.timeline.out_point = 2.0;
    p.engine.kind = EngineChoice::PathTracer;
    p.engine.spp = 64;
    p
}

fn seq(dir: &str) -> JobTarget {
    JobTarget::Sequence {
        dir: PathBuf::from(dir),
        name: "f".into(),
    }
}

fn queue_of(n: usize) -> RenderQueue {
    let mut q = RenderQueue::default();
    for i in 0..n {
        q.add(
            &project(),
            NewJob {
                name: format!("job{i}"),
                kind: JobKind::Animation,
                still_frame: 0,
                target: seq("/out"),
                video: None,
                replace: false,
                history: false,
            },
        )
        .unwrap();
    }
    q
}

fn names(q: &RenderQueue) -> Vec<&str> {
    q.jobs.iter().map(|j| j.name.as_str()).collect()
}

#[test]
fn a_job_is_a_snapshot() {
    let mut p = project();
    let mut q = RenderQueue::default();
    let id = q
        .add(
            &p,
            NewJob {
                name: "a".into(),
                kind: JobKind::Animation,
                still_frame: 0,
                target: seq("/out"),
                video: None,
                replace: false,
                history: false,
            },
        )
        .unwrap();
    // Editing the project afterwards doesn't reach the job.
    p.scene.sun.altitude = 80.0;
    p.timeline.out_point = 9.0;
    let spec = q.get(id).unwrap().spec(8192).unwrap();
    assert_eq!(spec.scene.sun.altitude, 30.0);
    assert_eq!(spec.frames, 30..60);
    assert_eq!(spec.engine, EngineChoice::PathTracer);
    assert_eq!(spec.pt.spp, 64);
    assert_eq!(spec.size, (1920, 1080));
    assert!(spec.skip_existing, "a run without Replace resumes");
}

#[test]
fn stills_render_their_frame_and_replace_turns_skipping_off() {
    let mut q = RenderQueue::default();
    let id = q
        .add(
            &project(),
            NewJob {
                name: "s".into(),
                kind: JobKind::Still,
                still_frame: 42,
                target: JobTarget::File("/out/s.png".into()),
                video: Some("/out/s.mp4".into()),
                replace: true,
                history: false,
            },
        )
        .unwrap();
    assert_eq!(q.get(id).unwrap().video, None, "stills are never videos");
    let spec = q.get(id).unwrap().spec(8192).unwrap();
    assert_eq!(spec.frames, 42..43);
    assert!(!spec.skip_existing);
}

#[test]
fn resume_skips_frames_on_disk() {
    let dir = std::env::temp_dir().join(format!("aktis-queue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f_0031.png"), b"x").unwrap();
    std::fs::write(dir.join("f_0033.png"), b"x").unwrap();
    let target = JobTarget::Sequence {
        dir: dir.clone(),
        name: "f".into(),
    };
    let mut q = RenderQueue::default();
    let id = q
        .add(
            &project(),
            NewJob {
                name: "a".into(),
                kind: JobKind::Animation,
                still_frame: 0,
                target,
                video: None,
                replace: false,
                history: false,
            },
        )
        .unwrap();
    let todo = q.get(id).unwrap().spec(8192).unwrap().frames_to_render();
    assert_eq!(todo.len(), 28);
    assert!(!todo.contains(&30) && !todo.contains(&32));
    assert_eq!(todo[0], 31);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_saved_queue_round_trips_and_running_jobs_come_back_interrupted() {
    let mut q = queue_of(3);
    q.jobs[0].status = QueueStatus::Done;
    q.jobs[1].status = QueueStatus::Rendering;
    q.jobs[1].frames_done = 7;
    q.jobs[2].status = QueueStatus::Failed("disk full".into());
    let text = serde_json::to_string(&q).unwrap();
    let back: RenderQueue = serde_json::from_str(&text).unwrap();
    assert_eq!(back, q);
    let restored = back.restored();
    assert_eq!(restored.jobs[1].status, QueueStatus::Interrupted);
    assert_eq!(restored.jobs[1].frames_done, 7);
    assert_eq!(restored.next_waiting(), Some(restored.jobs[1].id));
    // New ids don't clash with restored ones.
    let mut restored = restored;
    let id = restored
        .add(
            &project(),
            NewJob {
                name: "d".into(),
                kind: JobKind::Still,
                still_frame: 0,
                target: seq("/o"),
                video: None,
                replace: false,
                history: false,
            },
        )
        .unwrap();
    assert!(restored.jobs[..3].iter().all(|j| j.id != id));
    // Missing fields read as an empty queue.
    let empty: RenderQueue = serde_json::from_str("{}").unwrap();
    assert!(empty.jobs.is_empty());
}

#[test]
fn reorder_duplicate_remove_and_run_again() {
    let mut q = queue_of(3);
    let ids: Vec<u64> = q.jobs.iter().map(|j| j.id).collect();
    q.shift(ids[2], -1);
    assert_eq!(names(&q), ["job0", "job2", "job1"]);
    q.shift(ids[0], -1);
    assert_eq!(names(&q), ["job0", "job2", "job1"], "already on top");
    // The running job and its place stay put.
    q.get_mut(ids[0]).unwrap().status = QueueStatus::Rendering;
    q.shift(ids[2], -1);
    q.remove(ids[0]);
    assert_eq!(names(&q), ["job0", "job2", "job1"]);

    q.get_mut(ids[1]).unwrap().status = QueueStatus::Done;
    q.duplicate(ids[1]);
    assert_eq!(names(&q), ["job0", "job2", "job1", "job1"]);
    assert_eq!(q.jobs[3].status, QueueStatus::Queued);
    assert_ne!(q.jobs[3].id, ids[1]);

    q.get_mut(ids[2]).unwrap().status = QueueStatus::Cancelled;
    q.run_again(ids[2]);
    assert_eq!(q.get(ids[2]).unwrap().status, QueueStatus::Queued);
    q.run_again(ids[0]);
    assert_eq!(
        q.get(ids[0]).unwrap().status,
        QueueStatus::Rendering,
        "not a finished job"
    );

    q.clear_finished();
    assert_eq!(names(&q), ["job0", "job2", "job1"]);
    q.remove(ids[2]);
    assert_eq!(names(&q), ["job0", "job1"]);
}

#[test]
fn encode_again_is_for_finished_video_jobs() {
    let mut q = RenderQueue::default();
    let video = q
        .add(
            &project(),
            NewJob {
                name: "v".into(),
                kind: JobKind::Animation,
                still_frame: 0,
                target: seq("/out/v_frames"),
                video: Some("/out/v.mp4".into()),
                replace: false,
                history: false,
            },
        )
        .unwrap();
    let png = queue_of(1).jobs[0].clone();
    q.jobs.push(QueuedJob { id: 99, ..png });
    for id in [video, 99] {
        q.get_mut(id).unwrap().status = QueueStatus::Failed("ffmpeg failed".into());
        q.encode_again(id);
    }
    let v = q.get(video).unwrap();
    assert_eq!((&v.status, v.encode_only), (&QueueStatus::Queued, true));
    assert!(
        q.get(99).unwrap().status.is_finished(),
        "a PNG job has nothing to encode"
    );
    // Run again renders (missing frames) and encodes.
    q.get_mut(video).unwrap().status = QueueStatus::Cancelled;
    q.run_again(video);
    assert!(!q.get(video).unwrap().encode_only);
    assert!(QueueStatus::Encoding.is_running());
}

#[test]
fn a_job_loads_its_world_only_when_it_differs() {
    let request = crate::loader::LoadRequest {
        jar: "/mc/client.jar".into(),
        packs: vec![],
        mods: Vec::new(),
        max_texture_size: 128,
        world: "/mc/saves/A".into(),
        radius: 8,
        far_radius: 0,
        center: None,
        min_y: -64,
        max_y: 319,
        memory_budget_gb: 0,
        look: Default::default(),
        chunks: None,
        structure: None,
    };
    assert!(needs_load(&request, None));
    assert!(!needs_load(&request, Some(&request.clone())));
    for other in [
        crate::loader::LoadRequest {
            radius: 4,
            far_radius: 0,
            ..request.clone()
        },
        crate::loader::LoadRequest {
            packs: vec!["/p.zip".into()],
            ..request.clone()
        },
        crate::loader::LoadRequest {
            max_texture_size: 64,
            ..request.clone()
        },
        crate::loader::LoadRequest {
            world: "/mc/saves/B".into(),
            ..request.clone()
        },
    ] {
        assert!(needs_load(&request, Some(&other)));
    }
}

#[test]
fn the_queue_file_round_trips_in_the_project_folder() {
    let dir = std::env::temp_dir().join(format!("aktis-queuefile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert!(RenderQueue::read(&dir).unwrap().is_none(), "no file yet");

    let mut q = queue_of(3);
    q.jobs[0].status = QueueStatus::Done;
    q.jobs[1].status = QueueStatus::Rendering;
    q.jobs[1].frames_done = 12;
    q.jobs[2].status = QueueStatus::Failed("ffmpeg said \"no\"\nline 2".into());
    q.write(&dir).unwrap();
    assert!(!dir.join("queue.toml.tmp").exists());
    let back = RenderQueue::read(&dir).unwrap().unwrap();
    assert_eq!(back.jobs.len(), 3);
    assert_eq!(back.jobs[0].status, QueueStatus::Done);
    assert_eq!(
        back.jobs[1].status,
        QueueStatus::Interrupted,
        "running → interrupted"
    );
    assert_eq!(back.jobs[1].frames_done, 12);
    assert_eq!(back.jobs[2].status, q.jobs[2].status);
    assert_eq!(
        back.jobs[0].project().unwrap(),
        q.jobs[0].project().unwrap()
    );
    assert_eq!(names(&back), names(&q));

    // Emptied: the file goes.
    RenderQueue::default().write(&dir).unwrap();
    assert!(!dir.join(FILE_NAME).exists());
    std::fs::write(dir.join(FILE_NAME), "jobs = 3").unwrap();
    assert!(
        RenderQueue::read(&dir).is_err(),
        "a broken file is an error"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
