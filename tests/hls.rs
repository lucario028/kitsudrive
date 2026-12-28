use openlist_descargas::engine::DownloadManager;
use openlist_descargas::media::{hls_args, hls_segment_name_ok, rewrite_hls_playlist};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let hls_root = dir.path().join("hls");
    std::env::set_var("OPENLIST_HLS_ROOT", &hls_root);
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-hls-prueba".to_string();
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

fn write_clip(path: &Path, codec: &str) {
    let mut args = vec![
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x120:rate=8",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=22050",
        "-t",
        "2",
        "-c:v",
        codec,
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
    ];
    if codec == "libx265" {
        args.extend(["-tag:v", "hvc1"]);
    }
    let status = Command::new("ffmpeg")
        .args(&args)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg no pudo crear {}", path.display());
}

#[test]
fn playlist_y_argumentos_hls() {
    let playlist = rewrite_hls_playlist(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:4.0,\nseg_00000.ts\n",
        "tok en",
    );
    assert!(playlist.contains("seg_00000.ts?token=tok en"));
    assert!(playlist.lines().any(|line| line.starts_with("#EXTINF")));
    assert!(hls_segment_name_ok("seg_00012.ts"));
    assert!(!hls_segment_name_ok("seg_12.ts"));
    let args = hls_args(
        Path::new("/nas/peli.mkv"),
        0,
        0.0,
        "hevc",
        false,
        Path::new("/tmp/openlist-descargas-hls/demo/index.m3u8"),
        "seg_%05d.ts",
    );
    assert!(args.windows(2).any(|pair| pair == ["-bsf:v", "hevc_mp4toannexb"]));
    assert!(args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
    let h264 = hls_args(
        Path::new("/nas/peli.mkv"),
        0,
        0.0,
        "h264",
        false,
        Path::new("/tmp/openlist-descargas-hls/demo/index.m3u8"),
        "seg_%05d.ts",
    );
    assert!(h264.windows(2).any(|pair| pair == ["-bsf:v", "h264_mp4toannexb"]));
}

#[tokio::test]
async fn hls_token_playlist_y_range_206() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg no está disponible");
        return;
    }
    let (base, token, dir) = spawn().await;
    let mkv = dir.path().join("hdds/disco1/demo.mkv");
    let mp4 = dir.path().join("hdds/disco1/demo.mp4");
    write_clip(&mkv, "libx264");
    write_clip(&mp4, "libx264");
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let denied = http
        .post(format!("{base}/api/v1/stream/hls/start"))
        .json(&json!({ "path": "disco1/demo.mkv", "audio": 0, "mode": "remux", "start": 0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let started: Value = http
        .post(format!("{base}/api/v1/stream/hls/start"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/demo.mkv", "audio": 0, "mode": "remux", "start": 0 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let playlist = started["playlist"].as_str().expect("playlist");
    assert!(playlist.contains("/api/v1/stream/hls/"));
    assert!(playlist.contains("index.m3u8?token="));
    assert!(playlist.contains(&token));

    let bare = http
        .get(format!(
            "{base}/api/v1/stream/hls/{}/index.m3u8",
            started["session_id"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status(), 401);

    let list = http.get(format!("{base}{playlist}")).send().await.unwrap();
    assert_eq!(list.status(), 200);
    assert_eq!(
        list.headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "application/vnd.apple.mpegurl"
    );
    assert_eq!(
        list.headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "no-cache"
    );
    let body = list.text().await.unwrap();
    assert!(body.contains("#EXTM3U"), "{body}");
    let segment = body
        .lines()
        .find(|line| line.contains(".ts"))
        .expect("segmento en la lista")
        .trim()
        .to_string();
    assert!(segment.contains("token="), "{segment}");
    assert!(segment.contains(&token), "{segment}");

    let session = started["session_id"].as_str().unwrap();
    let segment_url = format!("{base}/api/v1/stream/hls/{session}/{segment}");
    let full = http.get(&segment_url).send().await.unwrap();
    assert_eq!(full.status(), 200);
    assert_eq!(
        full.headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "video/mp2t"
    );
    assert_eq!(
        full.headers()
            .get("accept-ranges")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "bytes"
    );
    let length = full
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    assert!(length > 0);
    assert_eq!(full.bytes().await.unwrap().len() as u64, length);

    let partial = http
        .get(&segment_url)
        .header("Range", "bytes=0-15")
        .send()
        .await
        .unwrap();
    assert_eq!(partial.status(), 206);
    assert_eq!(
        partial
            .headers()
            .get("content-range")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        format!("bytes 0-15/{length}")
    );
    assert_eq!(partial.bytes().await.unwrap().len(), 16);

    let mp4_range = http
        .get(format!(
            "{base}/api/v1/nas/file?path=disco1/demo.mp4&token={token}"
        ))
        .header("Range", "bytes=0-7")
        .send()
        .await
        .unwrap();
    assert_eq!(mp4_range.status(), 206);
    assert_eq!(
        mp4_range
            .headers()
            .get("accept-ranges")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "bytes"
    );
    assert!(mp4_range
        .headers()
        .get("content-range")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .starts_with("bytes 0-7/"));
    assert_eq!(mp4_range.bytes().await.unwrap().len(), 8);

    let stop = http
        .post(format!("{base}/api/v1/stream/hls/{session}/stop"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), 200);
    let gone = http.get(&segment_url).send().await.unwrap();
    assert_eq!(gone.status(), 404);
}
