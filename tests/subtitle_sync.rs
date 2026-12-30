use openlist_descargas::engine::DownloadManager;
use openlist_descargas::media::{probe_tracks, subtitle_sync_offset};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-subs".to_string();
    let state = ServerState::new(paths, manager, nas, token.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    state.set_listen_port(addr.port());
    let app = router(state);
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (format!("http://{addr}"), token, dir)
}

fn ffmpeg_ok() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn run_ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg")
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn cue_start(vtt: &str, text: &str) -> f64 {
    let lines: Vec<&str> = vtt.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if line.contains(text) {
            let timing = lines[..index]
                .iter()
                .rev()
                .find(|item| item.contains("-->"))
                .unwrap_or(&"");
            let start = timing.split("-->").next().unwrap_or("").trim();
            return parse_ts(start);
        }
    }
    panic!("no está el cue {text} en {vtt}");
}

fn parse_ts(value: &str) -> f64 {
    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        [h, m, s] => {
            h.parse::<f64>().unwrap() * 3600.0
                + m.parse::<f64>().unwrap() * 60.0
                + s.parse::<f64>().unwrap()
        }
        [m, s] => m.parse::<f64>().unwrap() * 60.0 + s.parse::<f64>().unwrap(),
        _ => panic!("tiempo inválido {value}"),
    }
}

fn write_fixtures(dir: &Path) {
    let base = dir.join("base.mkv");
    assert!(run_ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x240:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100",
        "-t",
        "6",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        base.to_str().unwrap(),
    ]));
    let early_audio = dir.join("early.mka");
    assert!(run_ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:sample_rate=44100",
        "-t",
        "8",
        "-c:a",
        "aac",
        early_audio.to_str().unwrap(),
    ]));
    fs::write(
        dir.join("cue.srt"),
        "1\n00:00:04,000 --> 00:00:05,000\nCueAt4\n",
    )
    .unwrap();
    fs::write(
        dir.join("early-sub.srt"),
        "1\n00:00:01,000 --> 00:00:02,000\nEarlySub\n\n2\n00:00:05,000 --> 00:00:06,000\nLaterSub\n",
    )
    .unwrap();

    assert!(run_ffmpeg(&[
        "-y",
        "-i",
        base.to_str().unwrap(),
        "-i",
        dir.join("cue.srt").to_str().unwrap(),
        "-map",
        "0",
        "-map",
        "1",
        "-c",
        "copy",
        dir.join("normal.mkv").to_str().unwrap(),
    ]));
    assert!(run_ffmpeg(&[
        "-y",
        "-itsoffset",
        "2",
        "-i",
        base.to_str().unwrap(),
        "-i",
        early_audio.to_str().unwrap(),
        "-i",
        dir.join("cue.srt").to_str().unwrap(),
        "-map",
        "0:v",
        "-map",
        "0:a",
        "-map",
        "1:a",
        "-map",
        "2:s",
        "-c",
        "copy",
        dir.join("early-audio.mkv").to_str().unwrap(),
    ]));
    assert!(run_ffmpeg(&[
        "-y",
        "-itsoffset",
        "3",
        "-i",
        base.to_str().unwrap(),
        "-i",
        dir.join("early-sub.srt").to_str().unwrap(),
        "-map",
        "0",
        "-map",
        "1",
        "-c",
        "copy",
        dir.join("early-sub.mkv").to_str().unwrap(),
    ]));
    assert!(run_ffmpeg(&[
        "-y",
        "-itsoffset",
        "10",
        "-i",
        base.to_str().unwrap(),
        "-itsoffset",
        "10",
        "-i",
        dir.join("cue.srt").to_str().unwrap(),
        "-map",
        "0",
        "-map",
        "1",
        "-c",
        "copy",
        dir.join("plus10.mkv").to_str().unwrap(),
    ]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subtitulos_siguen_el_cero_del_video_seleccionado() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let nas = dir.path().join("hdds/disco1");
    write_fixtures(&nas);

    let early_audio = probe_tracks(&nas.join("early-audio.mkv")).unwrap();
    assert!(early_audio.audio_tracks[1].start_time + 1.5 < early_audio.audio_tracks[0].start_time);
    assert!((subtitle_sync_offset(&early_audio, 0, "embedded", 0) - 2.0).abs() < 0.15);

    let early_sub = probe_tracks(&nas.join("early-sub.mkv")).unwrap();
    assert!(early_sub.subtitle_tracks[0].start_time + 1.5 < early_sub.video.as_ref().unwrap().start_time);
    assert!((subtitle_sync_offset(&early_sub, 0, "embedded", 0) - 2.0).abs() < 0.2);

    let normal = probe_tracks(&nas.join("normal.mkv")).unwrap();
    assert_eq!(subtitle_sync_offset(&normal, 0, "embedded", 0), 0.0);
    let plus10 = probe_tracks(&nas.join("plus10.mkv")).unwrap();
    assert!(plus10.video.as_ref().unwrap().start_time > 9.5);
    assert_eq!(subtitle_sync_offset(&plus10, 0, "embedded", 0), 0.0);

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let fetch = |name: &str| {
        let http = http.clone();
        let base = base.clone();
        let token = token.clone();
        let name = name.to_string();
        async move {
            http.get(format!(
                "{base}/api/v1/nas/media/subtitle?path=disco1/{name}&source=embedded&index=0&audio=0&token={token}"
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
        }
    };

    let normal_vtt = fetch("normal.mkv").await;
    assert!((cue_start(&normal_vtt, "CueAt4") - 4.0).abs() < 0.15, "{normal_vtt}");
    let plus_vtt = fetch("plus10.mkv").await;
    assert!((cue_start(&plus_vtt, "CueAt4") - 4.0).abs() < 0.15, "{plus_vtt}");
    let audio_vtt = fetch("early-audio.mkv").await;
    assert!((cue_start(&audio_vtt, "CueAt4") - 2.0).abs() < 0.2, "{audio_vtt}");
    let sub_vtt = fetch("early-sub.mkv").await;
    assert!((cue_start(&sub_vtt, "LaterSub") - 2.0).abs() < 0.25, "{sub_vtt}");
}
