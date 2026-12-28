use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::Value;
use std::fs;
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
    let token = "token-de-prueba".to_string();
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
        .map(|s| s.success())
        .unwrap_or(false)
}

fn write_fixture(dir: &std::path::Path) -> bool {
    let srt = dir.join("disco1").join("demo.es.srt");
    fs::write(
        &srt,
        "1\n00:00:00,000 --> 00:00:02,000\nHola desde el NAS\n",
    )
    .unwrap();
    let embedded = dir.join("embedded.srt");
    fs::write(
        &embedded,
        "1\n00:00:00,000 --> 00:00:02,000\nPista incrustada\n",
    )
    .unwrap();
    let out = dir.join("disco1").join("demo.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=44100",
            "-i",
        ])
        .arg(&embedded)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:a:0",
            "-map",
            "3:s:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a:0",
            "aac",
            "-c:a:1",
            "ac3",
            "-c:s",
            "srt",
            "-metadata:s:a:0",
            "language=jpn",
            "-metadata:s:a:1",
            "language=spa",
            "-metadata:s:s:0",
            "language=spa",
            "-t",
            "2",
        ])
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false) && out.is_file()
}

fn ffmpeg_pids_for(marker: &str) -> Vec<u32> {
    let output = Command::new("ps").args(["-eo", "pid,args"]).output().unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains("ffmpeg") && line.contains(marker))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}

#[tokio::test]
async fn pistas_subtitulos_remux_y_cierre_de_ffmpeg() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let nas = dir.path().join("hdds");
    assert!(write_fixture(&nas), "ffmpeg debía crear el video de prueba");
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let denied = http
        .get(format!("{base}/api/v1/nas/media/tracks?path=disco1/demo.mkv"))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let tracks: Value = http
        .get(format!("{base}/api/v1/nas/media/tracks?path=disco1/demo.mkv"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tracks["video"]["codec"], "h264");
    assert_eq!(tracks["container"], "MKV");
    assert!(tracks["file_size_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(tracks["duration_secs"].as_f64().unwrap_or(0.0) > 0.0);
    assert_eq!(tracks["video"]["resolution_label"], "240p");
    assert!(tracks["video"]["fps"].as_f64().unwrap_or(0.0) > 0.0);
    assert_eq!(tracks["audio_tracks"].as_array().unwrap().len(), 2);
    assert!(!tracks["audio_tracks"][0]["channel_layout"].as_str().unwrap_or("").is_empty());
    assert!(tracks["audio_tracks"][0]["sample_rate"].as_u64().unwrap_or(0) > 0);
    assert_eq!(tracks["audio_tracks"][0]["index"], 0);
    assert!(tracks["audio_tracks"][0]["label"]
        .as_str()
        .unwrap()
        .contains("Japonés"));
    assert!(tracks["audio_tracks"][1]["label"]
        .as_str()
        .unwrap()
        .contains("Español"));
    let subs = tracks["subtitle_tracks"].as_array().unwrap();
    assert!(subs.iter().any(|s| s["source"] == "embedded" && s["format"] == "SRT"));
    assert!(subs
        .iter()
        .any(|s| s["source"] == "external" && s["file"] == "demo.es.srt"));

    let embedded = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/demo.mkv&source=embedded&index=0&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(embedded.status(), 200);
    assert!(embedded
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/vtt"));
    let vtt = embedded.text().await.unwrap();
    assert!(vtt.contains("WEBVTT"), "{vtt}");
    assert!(vtt.contains("Pista incrustada"), "{vtt}");

    let external = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/demo.mkv&source=external&file=demo.es.srt&token={token}"
        ))
        .send()
        .await
        .unwrap();
    let ext = external.text().await.unwrap();
    assert!(ext.contains("WEBVTT"), "{ext}");
    assert!(ext.contains("Hola desde el NAS"), "{ext}");

    let shifted = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/demo.mkv&source=external&file=demo.es.srt&start=1.5&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(shifted.contains("Hola desde el NAS"), "{shifted}");
    assert!(shifted.contains("00:00:00.000 --> 00:00:00.500"), "{shifted}");

    let traversal = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/demo.mkv&source=external&file=../demo.es.srt&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), 400);

    let marker = nas.join("disco1").join("demo.mkv");
    let marker = marker.to_string_lossy().to_string();
    let response = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/demo.mkv&audio=1&mode=remux&start=0&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers().get("x-media-mode").unwrap(),
        "remux"
    );
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;
    let mut got = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while got.len() < 32 && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), stream.next()).await {
            Ok(Some(Ok(chunk))) => got.extend_from_slice(&chunk),
            _ => break,
        }
    }
    assert!(got.len() >= 8, "el remux debía empezar a enviar MP4");
    assert!(
        got.windows(4).any(|w| w == b"ftyp" || w == b"moov" || w == b"moof"),
        "la salida no parece MP4 fragmentado"
    );
    drop(stream);
    let mut gone = false;
    for _ in 0..20 {
        if ffmpeg_pids_for(&marker).is_empty() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "ffmpeg debía terminar al cerrar el cliente");

    let compat = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/demo.mkv&audio=0&mode=vaapi&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(compat.status(), 200);
    let mode = compat
        .headers()
        .get("x-media-mode")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(mode == "vaapi" || mode == "software", "{mode}");
    if !std::path::Path::new("/dev/dri/renderD128").exists() {
        assert_eq!(mode, "software");
    }
    let bytes = compat.bytes().await.unwrap();
    assert!(bytes.len() > 32);

    let openapi: Value = http
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(openapi["paths"]["/api/v1/nas/media/tracks"].is_object());
    assert!(openapi["paths"]["/api/v1/auth/pair/start"].is_object());
}

fn write_long_fixture(dir: &std::path::Path) -> bool {
    let out = dir.join("disco1").join("largo.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=44100",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:a:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "20",
            "-c:a:0",
            "ac3",
            "-c:a:1",
            "aac",
            "-t",
            "28",
        ])
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false) && out.is_file()
}

fn probe_duration(path: &std::path::Path) -> f64 {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0)
}

#[tokio::test]
async fn stream_remux_entrega_los_28_segundos_completos() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let nas = dir.path().join("hdds");
    assert!(write_long_fixture(&nas), "ffmpeg debía crear el MKV de 28s");
    let source = nas.join("disco1").join("largo.mkv");
    let source_duration = probe_duration(&source);
    assert!(
        source_duration >= 27.0,
        "el fixture debía durar al menos 27s, duró {source_duration}"
    );

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap();
    let response = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/largo.mkv&audio=0&mode=remux&start=0&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = response.bytes().await.unwrap();
    assert!(bytes.len() > 1024, "el stream debía traer el MP4 completo");
    let out = dir.path().join("largo-remux.mp4");
    fs::write(&out, &bytes).unwrap();
    let streamed = probe_duration(&out);
    assert!(
        streamed >= 25.0,
        "el stream se cortó antes de tiempo: duración {streamed}s, bytes {}",
        bytes.len()
    );
    assert!(
        streamed + 1.5 >= source_duration,
        "duración incompleta: origen {source_duration}s, stream {streamed}s"
    );
}

fn write_ass_fixture(dir: &std::path::Path) -> bool {
    let ass = dir.join("disco1").join("anime.ass");
    fs::write(
        &ass,
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\\an8}{\\pos(640,40)}Arriba\\Nsegunda linea\nDialogue: 0,0:00:05.00,0:00:08.50,Default,,0,0,0,,{\\fnArial}{\\c&H00FFFF&}Largo cue de anime con texto suficiente para verse\nDialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100{\\p0}\n",
    )
    .unwrap();
    let embedded = dir.join("embedded.ass");
    fs::copy(&ass, &embedded).unwrap();
    let out = dir.join("disco1").join("anime.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-i",
        ])
        .arg(&embedded)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:s:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "ass",
            "-t",
            "12",
        ])
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false) && out.is_file()
}

fn assert_clean_vtt(vtt: &str) {
    assert!(vtt.starts_with("WEBVTT"), "{vtt}");
    assert!(vtt.contains("Arriba"), "{vtt}");
    assert!(vtt.contains("segunda linea"), "{vtt}");
    assert!(vtt.contains("Largo cue de anime"), "{vtt}");
    assert!(!vtt.contains("{\\an8}"), "{vtt}");
    assert!(!vtt.contains("{\\pos"), "{vtt}");
    assert!(!vtt.contains("{\\p1}"), "{vtt}");
    assert!(!vtt.contains("\\N"), "{vtt}");
    assert!(!vtt.contains("m 0 0 l 100 0"), "{vtt}");
    for line in vtt.lines() {
        if line.contains("-->") {
            let (left, right) = line.split_once("-->").unwrap();
            assert!(left.trim().contains(':'), "{line}");
            assert!(right.trim().contains(':'), "{line}");
        }
    }
}

#[tokio::test]
async fn subtitulos_ass_embebidos_y_externos_se_limpian_y_cachean() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let nas = dir.path().join("hdds");
    assert!(write_ass_fixture(&nas), "ffmpeg debía crear el MKV con ASS");
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let tracks: Value = http
        .get(format!("{base}/api/v1/nas/media/tracks?path=disco1/anime.mkv"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let subs = tracks["subtitle_tracks"].as_array().unwrap();
    assert!(subs.iter().any(|s| s["codec"] == "ass" && s["source"] == "embedded" && s["playable"] == true));
    assert!(subs.iter().any(|s| s["source"] == "external" && s["file"] == "anime.ass"));

    let embedded = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/anime.mkv&source=embedded&index=0&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(embedded.status(), 200);
    let vtt = embedded.text().await.unwrap();
    assert_clean_vtt(&vtt);

    let cache_dir = std::path::Path::new("/tmp/openlist-descargas-subs");
    let cached: Vec<_> = fs::read_dir(cache_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|v| v.to_str()) == Some("vtt"))
        .collect();
    assert!(!cached.is_empty(), "la caché de subtítulos debía crear un .vtt");
    let first_mtime = cached[0].metadata().unwrap().modified().unwrap();

    let embedded_again = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/anime.mkv&source=embedded&index=0&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(embedded_again, vtt);
    let cached_again: Vec<_> = fs::read_dir(cache_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|v| v.to_str()) == Some("vtt"))
        .collect();
    let same = cached_again
        .iter()
        .any(|e| e.metadata().ok().and_then(|m| m.modified().ok()) == Some(first_mtime));
    assert!(same, "la segunda petición debía reutilizar la caché");

    let shifted = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/anime.mkv&source=embedded&index=0&start=2&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(shifted.starts_with("WEBVTT"), "{shifted}");
    assert!(shifted.contains("Arriba"), "{shifted}");
    assert!(shifted.contains("00:00:00.000 -->"), "{shifted}");
    assert!(!shifted.contains("00:00:01.000 --> 00:00:04.000"), "{shifted}");

    let external = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/anime.mkv&source=external&file=anime.ass&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_clean_vtt(&external);
}

#[tokio::test]
async fn salto_start_ajusta_stream_y_subtitulos() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let nas = dir.path().join("hdds");
    assert!(write_long_fixture(&nas), "ffmpeg debía crear el MKV de 28s");
    fs::write(
        nas.join("disco1").join("largo.es.srt"),
        "1\n00:00:00,000 --> 00:00:04,000\nInicio\n\n2\n00:00:12,000 --> 00:00:16,000\nSalto\n",
    )
    .unwrap();
    let source = nas.join("disco1").join("largo.mkv");
    let source_duration = probe_duration(&source);
    assert!(source_duration >= 27.0, "duración origen {source_duration}");

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap();
    let auth = format!("Bearer {token}");
    let tracks: Value = http
        .get(format!("{base}/api/v1/nas/media/tracks?path=disco1/largo.mkv"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let probed = tracks["video"]["duration"].as_f64().unwrap_or(0.0);
    assert!(
        (probed - source_duration).abs() < 1.0,
        "tracks debía exponer la duración real: {probed} vs {source_duration}"
    );

    let response = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/largo.mkv&audio=0&mode=remux&start=10&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mode = response
        .headers()
        .get("x-media-mode")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        mode == "vaapi" || mode == "software",
        "un salto debía recodificar para empezar en el segundo pedido, modo {mode}"
    );
    let bytes = response.bytes().await.unwrap();
    assert!(bytes.len() > 512, "el stream con start debía enviar MP4");
    let out = dir.path().join("largo-start.mp4");
    fs::write(&out, &bytes).unwrap();
    let streamed = probe_duration(&out);
    assert!(
        streamed + 5.0 < source_duration,
        "start=10 debía acortar el stream: origen {source_duration}s, stream {streamed}s"
    );
    assert!(
        streamed >= 12.0,
        "el stream desde el segundo 10 quedó demasiado corto: {streamed}s"
    );
    assert!(
        (streamed - (source_duration - 10.0)).abs() < 2.5,
        "el salto debía empezar cerca del segundo 10: origen {source_duration}s, stream {streamed}s"
    );

    let shifted = http
        .get(format!(
            "{base}/api/v1/nas/media/subtitle?path=disco1/largo.mkv&source=external&file=largo.es.srt&start=10&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(shifted.starts_with("WEBVTT"), "{shifted}");
    assert!(shifted.contains("Salto"), "{shifted}");
    assert!(!shifted.contains("Inicio"), "{shifted}");
    assert!(
        shifted.contains("00:00:02.000 --> 00:00:06.000"),
        "el WebVTT debía desplazarse 10s: {shifted}"
    );
}
