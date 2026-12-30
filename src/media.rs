//! Pistas de audio y subtítulos, remux para el navegador y transcodificación con fallback.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

pub const VAAPI_DEVICE: &str = "/dev/dri/renderD128";
pub const SUBTITLE_CACHE_DIR: &str = "/tmp/openlist-descargas-subs";
const SUBTITLE_CACHE_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const SUBTITLE_CACHE_VERSION: &str = "subs-v2";

#[derive(Debug, Clone, Serialize)]
pub struct VideoInfo {
    pub codec: String,
    pub profile: String,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub resolution_label: String,
    pub pix_fmt: String,
    pub bit_depth: u8,
    pub hdr: String,
    pub fps: f64,
    pub bitrate_bps: u64,
    pub color_space: String,
    pub color_transfer: String,
    pub color_primaries: String,
    pub start_time: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioTrack {
    pub index: usize,
    pub stream_index: usize,
    pub codec: String,
    pub profile: String,
    pub channels: u32,
    pub channel_layout: String,
    pub sample_rate: u32,
    pub bitrate_bps: u64,
    pub language: String,
    pub title: String,
    pub label: String,
    pub start_time: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleTrack {
    pub index: usize,
    pub stream_index: Option<usize>,
    pub codec: String,
    pub format: String,
    pub language: String,
    pub title: String,
    pub label: String,
    pub source: String,
    pub file: Option<String>,
    pub playable: bool,
    pub start_time: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaTracks {
    pub video: Option<VideoInfo>,
    pub audio_tracks: Vec<AudioTrack>,
    pub subtitle_tracks: Vec<SubtitleTrack>,
    pub container: String,
    pub file_size_bytes: u64,
    pub total_bitrate_bps: u64,
    pub duration_secs: f64,
    pub start_time: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamMode {
    Remux,
    Vaapi,
    Software,
}

impl StreamMode {
    pub fn parse(value: Option<&str>) -> Self {
        match value.unwrap_or("remux").trim().to_ascii_lowercase().as_str() {
            "vaapi" | "auto-transcode" | "compat" | "compatibility" => Self::Vaapi,
            "software" => Self::Software,
            _ => Self::Remux,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Remux => "remux",
            Self::Vaapi => "vaapi",
            Self::Software => "software",
        }
    }
}

pub fn ffprobe_bin() -> String {
    std::env::var("OPENLIST_FFPROBE").unwrap_or_else(|_| "ffprobe".into())
}

pub fn ffmpeg_bin() -> String {
    std::env::var("OPENLIST_FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

pub fn probe_tracks(path: &Path) -> Result<MediaTracks, String> {
    let output = Command::new(ffprobe_bin())
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("No se pudo ejecutar ffprobe: {e}"))?;
    if !output.status.success() {
        return Err("ffprobe no pudo leer el archivo".into());
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("ffprobe devolvió JSON inválido: {e}"))?;
    let mut tracks = tracks_from_probe(&value);
    if tracks.file_size_bytes == 0 {
        tracks.file_size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    if let Some(ext) = path.extension().and_then(|v| v.to_str()) {
        let from_ext = container_from_name(ext);
        if !from_ext.is_empty() {
            tracks.container = from_ext;
        }
    }
    tracks.subtitle_tracks.extend(external_subtitles(path));
    Ok(tracks)
}

pub fn tracks_from_probe(value: &Value) -> MediaTracks {
    let duration = parse_f64(value.pointer("/format/duration")).unwrap_or(0.0);
    let format_start = parse_f64(value.pointer("/format/start_time")).unwrap_or(0.0);
    let file_size_bytes = parse_u64(value.pointer("/format/size")).unwrap_or(0);
    let total_bitrate_bps = parse_u64(value.pointer("/format/bit_rate")).unwrap_or(0);
    let container = container_from_name(
        value
            .pointer("/format/format_name")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    let mut video = None;
    let mut audio_tracks = Vec::new();
    let mut subtitle_tracks = Vec::new();
    let mut audio_index = 0usize;
    let mut subtitle_index = 0usize;
    for stream in value
        .get("streams")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        let codec_type = stream
            .get("codec_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let codec = stream
            .get("codec_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let stream_index = stream.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let language = tag(stream, "language");
        let title = tag(stream, "title");
        let start_time = parse_f64(stream.get("start_time")).unwrap_or(0.0);
        match codec_type {
            "video" if video.is_none() => {
                let width = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let height = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let pix_fmt = stream
                    .get("pix_fmt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let color_transfer = stream
                    .get("color_transfer")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                video = Some(VideoInfo {
                    profile: stream
                        .get("profile")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    width,
                    height,
                    duration,
                    resolution_label: resolution_label(width, height),
                    bit_depth: bit_depth(stream, &pix_fmt),
                    hdr: hdr_label(&color_transfer, stream),
                    fps: stream_fps(stream),
                    bitrate_bps: parse_u64(stream.get("bit_rate")).unwrap_or(0),
                    color_space: stream
                        .get("color_space")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    color_primaries: stream
                        .get("color_primaries")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    color_transfer,
                    pix_fmt,
                    codec,
                    start_time,
                });
            }
            "audio" => {
                let channels = stream.get("channels").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let profile = stream
                    .get("profile")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                audio_tracks.push(AudioTrack {
                    index: audio_index,
                    stream_index,
                    label: audio_label(&language, &title, &codec, channels),
                    channel_layout: geek_channel_layout(
                        channels,
                        stream.get("channel_layout").and_then(|v| v.as_str()),
                    ),
                    sample_rate: parse_u64(stream.get("sample_rate")).unwrap_or(0) as u32,
                    bitrate_bps: parse_u64(stream.get("bit_rate")).unwrap_or(0),
                    profile,
                    codec,
                    channels,
                    language,
                    title,
                    start_time,
                });
                audio_index += 1;
            }
            "subtitle" if is_text_subtitle(&codec) || is_image_subtitle(&codec) => {
                let playable = is_text_subtitle(&codec);
                let mut label = subtitle_label(&language, &title, &codec, false);
                if !playable {
                    if !label.is_empty() {
                        label.push_str(" · ");
                    }
                    label.push_str("(imagen PGS/DVD, no texto)");
                }
                subtitle_tracks.push(SubtitleTrack {
                    index: subtitle_index,
                    stream_index: Some(stream_index),
                    label,
                    format: subtitle_format(&codec),
                    codec,
                    language,
                    title,
                    source: "embedded".into(),
                    file: None,
                    playable,
                    start_time,
                });
                subtitle_index += 1;
            }
            _ => {}
        }
    }
    MediaTracks {
        video,
        audio_tracks,
        subtitle_tracks,
        container,
        file_size_bytes,
        total_bitrate_bps,
        duration_secs: duration,
        start_time: format_start,
    }
}

pub fn external_subtitles(video: &Path) -> Vec<SubtitleTrack> {
    let Some(parent) = video.parent() else {
        return Vec::new();
    };
    let Some(base) = video.file_stem().and_then(|v| v.to_str()) else {
        return Vec::new();
    };
    let base_lower = base.to_ascii_lowercase();
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !is_external_subtitle_name(&lower) {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem == base_lower || stem.starts_with(&format!("{base_lower}.")) {
            files.push(name.to_string());
        }
    }
    files.sort();
    files
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let codec = external_subtitle_codec(&name);
            SubtitleTrack {
                index,
                stream_index: None,
                label: format!("Externo · {name}"),
                format: subtitle_format(codec),
                codec: codec.into(),
                language: String::new(),
                title: name.clone(),
                source: "external".into(),
                file: Some(name),
                playable: true,
                start_time: 0.0,
            }
        })
        .collect()
}

pub fn resolve_external_subtitle(video: &Path, file: &str) -> Result<PathBuf, String> {
    let name = Path::new(file)
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| "Nombre de subtítulo inválido".to_string())?;
    if name != file || name.contains("..") {
        return Err("Nombre de subtítulo inválido".into());
    }
    let allowed = external_subtitles(video);
    if !allowed.iter().any(|track| track.file.as_deref() == Some(name)) {
        return Err("Ese subtítulo externo no corresponde al video".into());
    }
    let path = video.parent().unwrap_or_else(|| Path::new(".")).join(name);
    if !path.is_file() {
        return Err("No se encontró el subtítulo".into());
    }
    Ok(path)
}

pub fn audio_codec_for(tracks: &MediaTracks, audio_index: usize) -> Result<String, String> {
    audio_codec_profile_for(tracks, audio_index).map(|(codec, _)| codec)
}

pub fn audio_codec_profile_for(
    tracks: &MediaTracks,
    audio_index: usize,
) -> Result<(String, String), String> {
    tracks
        .audio_tracks
        .iter()
        .find(|track| track.index == audio_index)
        .map(|track| (track.codec.clone(), track.profile.clone()))
        .ok_or_else(|| "Esa pista de audio no existe".to_string())
}

pub fn browser_audio_copy(codec: &str) -> bool {
    browser_audio_copy_profile(codec, "")
}

/// AAC-LC, MP3, Opus y Vorbis se pueden copiar al MP4 fragmentado.
/// HE-AAC / HE-AACv2 y otros perfiles AAC se recodifican a AAC-LC: el Chromium
/// de webOS puede arrancar y detenerse al terminar el primer fragmento.
pub fn browser_audio_copy_profile(codec: &str, profile: &str) -> bool {
    match codec.trim().to_ascii_lowercase().as_str() {
        "aac" => aac_profile_is_lc(profile),
        "mp3" | "opus" | "vorbis" => true,
        _ => false,
    }
}

/// En el navegador nativo de webOS, un AAC sin perfil o con perfil `unknown`
/// también se recodifica a AAC-LC. El resto de clientes sigue copiando ese AAC.
pub fn webos_audio_copy_profile(codec: &str, profile: &str) -> bool {
    if codec.trim().eq_ignore_ascii_case("aac") {
        let profile = profile.trim().to_ascii_lowercase();
        if profile.is_empty() || profile == "unknown" {
            return false;
        }
    }
    browser_audio_copy_profile(codec, profile)
}

fn aac_profile_is_lc(profile: &str) -> bool {
    let profile = profile.trim().to_ascii_lowercase();
    if profile.is_empty() || profile == "unknown" || profile == "lc" {
        return true;
    }
    if profile.contains("he-aac")
        || profile.contains("he aac")
        || profile.contains("heaac")
        || profile == "he"
        || profile.contains("sbr")
    {
        return false;
    }
    profile.contains("lc")
}

pub fn vaapi_available() -> bool {
    Path::new(VAAPI_DEVICE).exists()
}

pub fn is_hevc_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "hevc" | "h265" | "hev1" | "hvc1"
    )
}

pub fn is_h264_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "h264" | "avc" | "avc1"
    )
}

pub fn remux_args(
    path: &Path,
    audio_index: usize,
    audio_codec: &str,
    audio_profile: &str,
    start: f64,
) -> Vec<String> {
    remux_args_for(path, audio_index, audio_codec, audio_profile, start, false)
}

pub fn remux_args_webos(
    path: &Path,
    audio_index: usize,
    audio_codec: &str,
    audio_profile: &str,
    start: f64,
) -> Vec<String> {
    remux_args_for(path, audio_index, audio_codec, audio_profile, start, true)
}

fn remux_args_for(
    path: &Path,
    audio_index: usize,
    audio_codec: &str,
    audio_profile: &str,
    start: f64,
    webos: bool,
) -> Vec<String> {
    let mut args = stream_prefix(webos);
    if start > 0.0 {
        args.push("-ss".into());
        args.push(format_start(start));
    }
    args.push("-i".into());
    args.push(path.display().to_string());
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        format!("0:a:{audio_index}"),
        "-c:v".into(),
        "copy".into(),
        "-sn".into(),
        "-dn".into(),
    ]);
    let copy_audio = if webos {
        webos_audio_copy_profile(audio_codec, audio_profile)
    } else {
        browser_audio_copy_profile(audio_codec, audio_profile)
    };
    if copy_audio {
        args.extend(["-c:a".into(), "copy".into()]);
    } else {
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-profile:a".into(),
            "aac_low".into(),
            "-ac".into(),
            "2".into(),
            "-b:a".into(),
            "192k".into(),
        ]);
    }
    args.extend(mp4_pipe_args_for(webos));
    args
}

pub fn vaapi_args(path: &Path, audio_index: usize, start: f64) -> Vec<String> {
    vaapi_args_for(path, audio_index, start, false)
}

pub fn vaapi_args_webos(path: &Path, audio_index: usize, start: f64) -> Vec<String> {
    vaapi_args_for(path, audio_index, start, true)
}

fn vaapi_args_for(path: &Path, audio_index: usize, start: f64, webos: bool) -> Vec<String> {
    let mut args = stream_prefix(webos);
    args.extend([
        "-hwaccel".into(),
        "vaapi".into(),
        "-hwaccel_device".into(),
        VAAPI_DEVICE.into(),
        "-hwaccel_output_format".into(),
        "vaapi".into(),
    ]);
    if start > 0.0 {
        args.push("-ss".into());
        args.push(format_start(start));
    }
    args.push("-i".into());
    args.push(path.display().to_string());
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        format!("0:a:{audio_index}?"),
        "-vf".into(),
        "scale_vaapi=format=nv12".into(),
        "-c:v".into(),
        "h264_vaapi".into(),
        "-c:a".into(),
        "aac".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "192k".into(),
        "-sn".into(),
        "-dn".into(),
    ]);
    args.extend(mp4_pipe_args_for(webos));
    args
}

pub fn software_args(path: &Path, audio_index: usize, start: f64) -> Vec<String> {
    software_args_for(path, audio_index, start, false)
}

pub fn software_args_webos(path: &Path, audio_index: usize, start: f64) -> Vec<String> {
    software_args_for(path, audio_index, start, true)
}

fn software_args_for(path: &Path, audio_index: usize, start: f64, webos: bool) -> Vec<String> {
    let mut args = stream_prefix(webos);
    if start > 0.0 {
        args.push("-ss".into());
        args.push(format_start(start));
    }
    args.push("-i".into());
    args.push(path.display().to_string());
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        format!("0:a:{audio_index}?"),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "ultrafast".into(),
        "-crf".into(),
        "23".into(),
        "-c:a".into(),
        "aac".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "192k".into(),
        "-sn".into(),
        "-dn".into(),
    ]);
    args.extend(mp4_pipe_args_for(webos));
    args
}

pub fn subtitle_args_embedded(path: &Path, stream_index: usize) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        path.display().to_string(),
        "-map".into(),
        format!("0:{stream_index}"),
        "-f".into(),
        "webvtt".into(),
        "pipe:1".into(),
    ]
}

pub fn subtitle_args_ass_copy(path: &Path, stream_index: usize) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        path.display().to_string(),
        "-map".into(),
        format!("0:{stream_index}"),
        "-c:s".into(),
        "copy".into(),
        "-f".into(),
        "ass".into(),
        "pipe:1".into(),
    ]
}

pub fn subtitle_args_file(path: &Path) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        path.display().to_string(),
        "-f".into(),
        "webvtt".into(),
        "pipe:1".into(),
    ]
}

/// Desfase para alinear subtítulos con el cero del video/audio seleccionado.
/// ffmpeg entrega el WebVTT relativo al inicio de la pista de subtítulos, y el
/// remux pone en cero el inicio de las pistas seleccionadas.
pub fn subtitle_sync_offset(
    tracks: &MediaTracks,
    audio_index: usize,
    source: &str,
    subtitle_index: usize,
) -> f64 {
    let playback_zero = playback_start_time(tracks, audio_index);
    let subtitle_zero = if source == "external" {
        tracks.start_time
    } else {
        tracks
            .subtitle_tracks
            .iter()
            .find(|track| track.source == "embedded" && track.index == subtitle_index)
            .map(|track| track.start_time)
            .unwrap_or(tracks.start_time)
    };
    let offset = playback_zero - subtitle_zero;
    if offset.abs() < 0.02 {
        0.0
    } else {
        offset
    }
}

fn playback_start_time(tracks: &MediaTracks, audio_index: usize) -> f64 {
    let video = tracks.video.as_ref().map(|video| video.start_time);
    let audio = tracks
        .audio_tracks
        .iter()
        .find(|track| track.index == audio_index)
        .map(|track| track.start_time);
    match (video, audio) {
        (Some(video), Some(audio)) => video.min(audio),
        (Some(video), None) => video,
        (None, Some(audio)) => audio,
        (None, None) => tracks.start_time,
    }
}

pub fn align_webvtt(input: &[u8], offset: f64) -> Vec<u8> {
    if !offset.is_finite() || offset.abs() < 0.001 {
        return input.to_vec();
    }
    let text = String::from_utf8_lossy(input);
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        if let Some((left, right)) = line.split_once("-->") {
            let start_ts = parse_vtt_time(left.trim());
            let end_ts = parse_vtt_time(right.split_whitespace().next().unwrap_or(""));
            if let (Some(cue_start), Some(cue_end)) = (start_ts, end_ts) {
                let shifted_start = cue_start - offset;
                let shifted_end = cue_end - offset;
                if shifted_end <= 0.0 {
                    skipping = true;
                    continue;
                }
                skipping = false;
                let rest = right
                    .split_whitespace()
                    .skip(1)
                    .collect::<Vec<_>>()
                    .join(" ");
                let start_label = format_vtt_time(shifted_start.max(0.0));
                let end_label = format_vtt_time(shifted_end.max(0.0));
                if rest.is_empty() {
                    out.push_str(&format!("{start_label} --> {end_label}\n"));
                } else {
                    out.push_str(&format!("{start_label} --> {end_label} {rest}\n"));
                }
                continue;
            }
        }
        if skipping {
            if line.trim().is_empty() {
                skipping = false;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}

pub fn shift_webvtt(input: &[u8], start: f64) -> Vec<u8> {
    if start <= 0.0 {
        return input.to_vec();
    }
    let text = String::from_utf8_lossy(input);
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        if let Some((left, right)) = line.split_once("-->") {
            let start_ts = parse_vtt_time(left.trim());
            let end_ts = parse_vtt_time(right.split_whitespace().next().unwrap_or(""));
            if let (Some(cue_start), Some(cue_end)) = (start_ts, end_ts) {
                if cue_end <= start {
                    skipping = true;
                    continue;
                }
                skipping = false;
                let shifted_start = (cue_start - start).max(0.0);
                let shifted_end = (cue_end - start).max(0.0);
                let rest = right
                    .split_whitespace()
                    .skip(1)
                    .collect::<Vec<_>>()
                    .join(" ");
                if rest.is_empty() {
                    out.push_str(&format!(
                        "{} --> {}\n",
                        format_vtt_time(shifted_start),
                        format_vtt_time(shifted_end)
                    ));
                } else {
                    out.push_str(&format!(
                        "{} --> {} {}\n",
                        format_vtt_time(shifted_start),
                        format_vtt_time(shifted_end),
                        rest
                    ));
                }
                continue;
            }
        }
        if skipping {
            if line.trim().is_empty() {
                skipping = false;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}

fn parse_vtt_time(value: &str) -> Option<f64> {
    let value = value.trim().replace(',', ".");
    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        [h, m, s] => Some(h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?),
        [m, s] => Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?),
        _ => None,
    }
}

fn format_vtt_time(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let hours = total_ms / 3_600_000;
    let minutes = (total_ms % 3_600_000) / 60_000;
    let secs = (total_ms % 60_000) / 1000;
    let millis = total_ms % 1000;
    format!("{hours:02}:{minutes:02}:{secs:02}.{millis:03}")
}

pub fn convert_subtitle(args: &[String]) -> Result<Vec<u8>, String> {
    let output = Command::new(ffmpeg_bin())
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("ffmpeg no pudo convertir el subtítulo".into());
    }
    Ok(output.stdout)
}

pub fn subtitle_cache_dir() -> PathBuf {
    std::env::var("OPENLIST_SUBS_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(SUBTITLE_CACHE_DIR))
}

pub fn load_subtitle_vtt(
    video: &Path,
    source: &str,
    index: usize,
    file: Option<&str>,
) -> Result<Vec<u8>, String> {
    cleanup_subtitle_cache();
    let (cache_path, codec, stream_index, external_path) =
        subtitle_cache_target(video, source, index, file)?;
    let key = cache_path
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("subs")
        .to_string();
    let lock = subtitle_lock(&key);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if cache_path.is_file() {
        return fs::read(&cache_path).map_err(|e| e.to_string());
    }
    let raw = extract_subtitle_bytes(video, source, &codec, stream_index, external_path.as_deref())?;
    let cleaned = normalize_webvtt(&raw);
    if let Some(parent) = cache_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = cache_path.with_extension("vtt.part");
    fs::write(&tmp, &cleaned).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &cache_path).map_err(|e| e.to_string())?;
    Ok(cleaned)
}

pub fn normalize_webvtt(input: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(input).replace('\u{feff}', "");
    let mut cues = Vec::new();
    let mut current_time: Option<(f64, f64, String)> = None;
    let mut current_text: Vec<String> = Vec::new();
    let flush = |cues: &mut Vec<String>, time: &mut Option<(f64, f64, String)>, lines: &mut Vec<String>| {
        if let Some((start, end, rest)) = time.take() {
            let body = clean_subtitle_text(&lines.join("\n"));
            lines.clear();
            if body.is_empty() || end <= start {
                return;
            }
            let mut cue = format!("{} --> {}", format_vtt_time(start), format_vtt_time(end));
            if !rest.is_empty() {
                cue.push(' ');
                cue.push_str(&rest);
            }
            cue.push('\n');
            cue.push_str(&body);
            cues.push(cue);
        } else {
            lines.clear();
        }
    };
    let mut skipping_block = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if skipping_block {
            if trimmed.is_empty() {
                skipping_block = false;
            }
            continue;
        }
        if trimmed == "STYLE" || trimmed.starts_with("STYLE ") || trimmed == "NOTE" || trimmed.starts_with("NOTE ") || trimmed == "REGION" {
            flush(&mut cues, &mut current_time, &mut current_text);
            skipping_block = true;
            continue;
        }
        if let Some((left, right)) = split_timing_line(line) {
            flush(&mut cues, &mut current_time, &mut current_text);
            let start = parse_vtt_time(left);
            let end_token = right.split_whitespace().next().unwrap_or("");
            let end = parse_vtt_time(end_token);
            if let (Some(start), Some(end)) = (start, end) {
                let rest = right.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
                current_time = Some((start, end, rest));
            }
            continue;
        }
        if current_time.is_some() {
            if trimmed.is_empty() {
                flush(&mut cues, &mut current_time, &mut current_text);
            } else {
                current_text.push(line.to_string());
            }
        }
    }
    flush(&mut cues, &mut current_time, &mut current_text);
    let cues = dedupe_overlapping_cues(cues);
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&cue);
        out.push_str("\n\n");
    }
    out.into_bytes()
}

fn ffmpeg_stream_prefix() -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-fflags".into(),
        "+genpts+discardcorrupt".into(),
        "-thread_queue_size".into(),
        "1024".into(),
    ]
}

fn ffmpeg_webos_stream_prefix() -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-fflags".into(),
        "+genpts+discardcorrupt".into(),
    ]
}

fn stream_prefix(webos: bool) -> Vec<String> {
    if webos {
        ffmpeg_webos_stream_prefix()
    } else {
        ffmpeg_stream_prefix()
    }
}

/// Fotograma clave en `at` o el inmediatamente anterior. Si ffprobe falla, devuelve `at`.
pub fn keyframe_at_or_before(path: &Path, at: f64) -> f64 {
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    if at <= 0.05 {
        return 0.0;
    }
    let interval = format!("0%{at:.3}");
    let output = Command::new(ffprobe_bin())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-read_intervals",
            &interval,
            "-show_entries",
            "packet=pts_time,dts_time,flags",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output();
    let Ok(output) = output else {
        return at;
    };
    if !output.status.success() {
        return at;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut best: Option<f64> = None;
    for line in text.lines() {
        let mut parts = line.split(',');
        let pts = parts.next().unwrap_or("").trim();
        let dts = parts.next().unwrap_or("").trim();
        let flags = parts.next().unwrap_or("").trim();
        if !flags.contains('K') {
            continue;
        }
        let stamp = pts
            .parse::<f64>()
            .ok()
            .or_else(|| dts.parse::<f64>().ok())
            .filter(|value| value.is_finite());
        let Some(stamp) = stamp else {
            continue;
        };
        if stamp <= at + 0.05 && best.map(|prev| stamp >= prev).unwrap_or(true) {
            best = Some(stamp.max(0.0));
        }
    }
    best.unwrap_or(at)
}

/// Argumentos HLS para Safari/iPadOS. Remux copia el video a MPEG-TS Annex B
/// y marca HEVC como `hvc1`. El modo compatible recodifica a H.264.
pub fn hls_args(
    path: &Path,
    audio_index: usize,
    start: f64,
    video_codec: &str,
    transcode: bool,
    playlist: &Path,
    segment_pattern: &str,
) -> Vec<String> {
    let mut args = ffmpeg_stream_prefix();
    if start > 0.0 {
        args.push("-ss".into());
        args.push(format_start(start));
    }
    args.push("-i".into());
    args.push(path.display().to_string());
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        format!("0:a:{audio_index}?"),
        "-sn".into(),
        "-dn".into(),
    ]);
    if transcode {
        args.extend([
            "-c:v".into(),
            "libx264".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-profile:v".into(),
            "high".into(),
            "-level".into(),
            "4.1".into(),
            "-preset".into(),
            "veryfast".into(),
        ]);
    } else {
        args.extend(["-c:v".into(), "copy".into()]);
        if is_hevc_codec(video_codec) {
            args.extend([
                "-bsf:v".into(),
                "hevc_mp4toannexb".into(),
                "-tag:v".into(),
                "hvc1".into(),
            ]);
        } else if is_h264_codec(video_codec) || video_codec.trim().is_empty() {
            args.extend(["-bsf:v".into(), "h264_mp4toannexb".into()]);
        }
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "192k".into(),
        "-f".into(),
        "hls".into(),
        "-hls_time".into(),
        "4".into(),
        "-hls_list_size".into(),
        "0".into(),
        "-hls_flags".into(),
        "independent_segments".into(),
        "-hls_segment_filename".into(),
        segment_pattern.into(),
    ]);
    args.push(playlist.display().to_string());
    args
}

pub fn rewrite_hls_playlist(playlist: &str, token: &str) -> String {
    let token = token.trim();
    playlist
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || token.is_empty() {
                return line.to_string();
            }
            if trimmed.contains("token=") {
                return trimmed.to_string();
            }
            let sep = if trimmed.contains('?') { '&' } else { '?' };
            format!("{trimmed}{sep}token={token}")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn hls_segment_name_ok(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("seg_") else {
        return false;
    };
    let Some(digits) = rest.strip_suffix(".ts") else {
        return false;
    };
    digits.len() == 5 && digits.chars().all(|ch| ch.is_ascii_digit())
}

fn mp4_pipe_args() -> Vec<String> {
    vec![
        "-avoid_negative_ts".into(),
        "make_zero".into(),
        "-max_muxing_queue_size".into(),
        "4096".into(),
        "-max_interleave_delta".into(),
        "0".into(),
        "-flush_packets".into(),
        "1".into(),
        "-f".into(),
        "mp4".into(),
        "-movflags".into(),
        "frag_keyframe+empty_moov+default_base_moof".into(),
        "pipe:1".into(),
    ]
}

fn mp4_pipe_args_for(webos: bool) -> Vec<String> {
    if !webos {
        return mp4_pipe_args();
    }
    vec![
        "-avoid_negative_ts".into(),
        "make_zero".into(),
        "-max_muxing_queue_size".into(),
        "4096".into(),
        "-f".into(),
        "mp4".into(),
        "-movflags".into(),
        "frag_keyframe+empty_moov+default_base_moof".into(),
        "pipe:1".into(),
    ]
}

fn format_start(start: f64) -> String {
    format!("{start:.3}")
}

fn tag(stream: &Value, key: &str) -> String {
    stream
        .pointer(&format!("/tags/{key}"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn is_text_subtitle(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text" | "sami" | "microdvd"
    )
}

fn is_image_subtitle(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvdsub" | "pgssub"
    )
}

fn is_external_subtitle_name(lower: &str) -> bool {
    lower.ends_with(".srt")
        || lower.ends_with(".vtt")
        || lower.ends_with(".ass")
        || lower.ends_with(".ssa")
}

fn external_subtitle_codec(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".vtt") {
        "webvtt"
    } else if lower.ends_with(".ass") {
        "ass"
    } else if lower.ends_with(".ssa") {
        "ssa"
    } else {
        "subrip"
    }
}

fn subtitle_lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(key.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn cleanup_subtitle_cache() {
    let dir = subtitle_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now.duration_since(modified).unwrap_or_default() > SUBTITLE_CACHE_MAX_AGE {
            let _ = fs::remove_file(path);
        }
    }
}

fn file_stamp(path: &Path) -> String {
    let meta = fs::metadata(path).ok();
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let len = meta.map(|m| m.len()).unwrap_or(0);
    format!("{}:{mtime}:{len}", path.display())
}

fn cache_file_name(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}.vtt", hasher.finalize())
}

fn subtitle_cache_target(
    video: &Path,
    source: &str,
    index: usize,
    file: Option<&str>,
) -> Result<(PathBuf, String, Option<usize>, Option<PathBuf>), String> {
    if source == "external" {
        let name = file.ok_or_else(|| "Falta el archivo de subtítulo".to_string())?;
        let path = resolve_external_subtitle(video, name)?;
        let codec = external_subtitle_codec(name).to_string();
        let key = cache_file_name(&[
            SUBTITLE_CACHE_VERSION,
            &file_stamp(video),
            &file_stamp(&path),
            "external",
            name,
            &codec,
        ]);
        return Ok((subtitle_cache_dir().join(key), codec, None, Some(path)));
    }
    let tracks = probe_tracks(video)?;
    let track = tracks
        .subtitle_tracks
        .iter()
        .find(|track| track.source == "embedded" && track.index == index)
        .ok_or_else(|| "Esa pista de subtítulos no existe".to_string())?;
    if !track.playable {
        return Err("Esa pista es de imagen PGS/DVD y no se puede mostrar como texto".into());
    }
    let stream_index = track
        .stream_index
        .ok_or_else(|| "La pista incrustada no tiene índice".to_string())?;
    let key = cache_file_name(&[
        SUBTITLE_CACHE_VERSION,
        &file_stamp(video),
        "embedded",
        &index.to_string(),
        &stream_index.to_string(),
        &track.codec,
    ]);
    Ok((
        subtitle_cache_dir().join(key),
        track.codec.clone(),
        Some(stream_index),
        None,
    ))
}

fn extract_subtitle_bytes(
    video: &Path,
    source: &str,
    codec: &str,
    stream_index: Option<usize>,
    external_path: Option<&Path>,
) -> Result<Vec<u8>, String> {
    let ass_like = matches!(codec.to_ascii_lowercase().as_str(), "ass" | "ssa");
    if source == "external" {
        let path = external_path.ok_or_else(|| "Falta el archivo de subtítulo".to_string())?;
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vtt"))
        {
            return fs::read(path).map_err(|e| e.to_string());
        }
        return convert_subtitle(&subtitle_args_file(path));
    }
    let stream_index = stream_index.ok_or_else(|| "La pista incrustada no tiene índice".to_string())?;
    if ass_like {
        if let Ok(ass) = convert_subtitle(&subtitle_args_ass_copy(video, stream_index)) {
            let dir = subtitle_cache_dir();
            let _ = fs::create_dir_all(&dir);
            let tmp = dir.join(format!(
                "extract-{}-{}-{}-{}.ass",
                std::process::id(),
                stream_index,
                subtitle_temp_nonce(),
                cache_file_name(&[&video.display().to_string(), &stream_index.to_string()])
                    .trim_end_matches(".vtt")
            ));
            if fs::write(&tmp, &ass).is_ok() {
                let converted = convert_subtitle(&subtitle_args_file(&tmp));
                let _ = fs::remove_file(&tmp);
                if converted.is_ok() {
                    return converted;
                }
            }
        }
    }
    convert_subtitle(&subtitle_args_embedded(video, stream_index))
}

fn split_timing_line(line: &str) -> Option<(&str, &str)> {
    let (left, right) = line.split_once("-->")?;
    if parse_vtt_time(left.trim()).is_some() {
        Some((left.trim(), right.trim()))
    } else {
        None
    }
}

fn subtitle_temp_nonce() -> u64 {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn clean_subtitle_text(input: &str) -> String {
    let text = input.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
    let mut visible = String::new();
    let mut drawing = false;
    let mut invisible = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut tag = String::new();
            for next in chars.by_ref() {
                if next == '}' {
                    break;
                }
                tag.push(next);
            }
            apply_ass_tag(&tag, &mut drawing, &mut invisible);
            continue;
        }
        if drawing || invisible {
            continue;
        }
        visible.push(ch);
    }
    let mut lines = Vec::new();
    for line in visible.lines() {
        let line = line.trim();
        if line.is_empty() || is_ass_drawing(line) {
            continue;
        }
        if lines.last().map(|prev: &String| prev == line).unwrap_or(false) {
            continue;
        }
        if lines.iter().any(|prev| prev == line) {
            continue;
        }
        lines.push(line.to_string());
    }
    lines.join("\n")
}

fn apply_ass_tag(tag: &str, drawing: &mut bool, invisible: &mut bool) {
    let lower = tag.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find('\\') {
        rest = &rest[pos + 1..];
        if let Some(level) = rest.strip_prefix('p') {
            let digits: String = level.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if let Ok(value) = digits.parse::<i32>() {
                *drawing = value > 0;
            }
        }
        if rest.starts_with("alpha") || rest.starts_with("1a") || rest.starts_with("2a") || rest.starts_with("3a") || rest.starts_with("4a") {
            if ass_alpha_hidden(rest) {
                *invisible = true;
            } else if rest.contains("&h00") || rest.ends_with('0') {
                *invisible = false;
            }
        }
    }
}

fn ass_alpha_hidden(tag: &str) -> bool {
    let Some(start) = tag.find("&h") else {
        return false;
    };
    let hex: String = tag[start + 2..]
        .chars()
        .take_while(|ch| ch.is_ascii_hexdigit())
        .collect();
    u8::from_str_radix(&hex, 16).ok() == Some(0xff)
}

fn dedupe_overlapping_cues(cues: Vec<String>) -> Vec<String> {
    let mut kept: Vec<(f64, f64, String, String)> = Vec::new();
    for cue in cues {
        let mut lines = cue.lines();
        let Some(timing) = lines.next() else {
            continue;
        };
        let text = lines.collect::<Vec<_>>().join("\n");
        let Some((left, right)) = timing.split_once("-->") else {
            continue;
        };
        let start = parse_vtt_time(left.trim()).unwrap_or(0.0);
        let end = parse_vtt_time(right.split_whitespace().next().unwrap_or("")).unwrap_or(0.0);
        if kept.iter().any(|(prev_start, prev_end, prev_text, _)| {
            prev_text == &text && start < *prev_end && end > *prev_start
        }) {
            continue;
        }
        kept.push((start, end, text, cue));
    }
    kept.into_iter().map(|(_, _, _, cue)| cue).collect()
}

fn is_ass_drawing(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut saw_draw = false;
    for token in trimmed.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if matches!(lower.as_str(), "m" | "n" | "l" | "b" | "s" | "p" | "c") {
            saw_draw = true;
            continue;
        }
        if token.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '-') {
            continue;
        }
        return false;
    }
    saw_draw
}

fn audio_label(language: &str, title: &str, codec: &str, channels: u32) -> String {
    let mut parts = Vec::new();
    let lang = language_name(language);
    if !lang.is_empty() {
        parts.push(lang);
    } else if !title.is_empty() {
        parts.push(title.to_string());
    }
    let codec_label = codec_name(codec);
    let layout = channel_layout(channels);
    if layout.is_empty() {
        parts.push(codec_label);
    } else {
        parts.push(format!("{codec_label} {layout}"));
    }
    if !title.is_empty() && language_name(language) != title && parts.first().map(|s| s.as_str()) != Some(title)
    {
        parts.push(title.to_string());
    }
    parts.join(" · ")
}

fn subtitle_label(language: &str, title: &str, codec: &str, external: bool) -> String {
    let mut parts = Vec::new();
    if external {
        parts.push("Externo".into());
    }
    let lang = language_name(language);
    if !lang.is_empty() {
        parts.push(lang);
    }
    if !title.is_empty() {
        parts.push(title.to_string());
    }
    if parts.is_empty() {
        parts.push(codec_name(codec));
    }
    parts.join(" · ")
}

fn language_name(code: &str) -> String {
    match code.to_ascii_lowercase().as_str() {
        "es" | "spa" => "Español".into(),
        "en" | "eng" => "Inglés".into(),
        "ja" | "jp" | "jpn" => "Japonés".into(),
        "fr" | "fra" | "fre" => "Francés".into(),
        "de" | "deu" | "ger" => "Alemán".into(),
        "it" | "ita" => "Italiano".into(),
        "pt" | "por" => "Portugués".into(),
        "ca" | "cat" => "Catalán".into(),
        "gl" | "glg" => "Gallego".into(),
        "eu" | "eus" | "baq" => "Euskera".into(),
        "" | "und" => String::new(),
        other => other.to_ascii_uppercase(),
    }
}

fn codec_name(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "aac" => "AAC".into(),
        "ac3" => "AC3".into(),
        "eac3" => "EAC3".into(),
        "dts" => "DTS".into(),
        "truehd" => "TrueHD".into(),
        "flac" => "FLAC".into(),
        "mp3" => "MP3".into(),
        "opus" => "Opus".into(),
        "vorbis" => "Vorbis".into(),
        "subrip" | "srt" => "SRT".into(),
        "ass" => "ASS".into(),
        "ssa" => "SSA".into(),
        "webvtt" => "WebVTT".into(),
        "mov_text" => "TX3G".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn channel_layout(channels: u32) -> String {
    match channels {
        1 => "mono".into(),
        2 => "estéreo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        0 => String::new(),
        n => format!("{n} canales"),
    }
}

fn parse_f64(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_u64().map(|n| n as f64))
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

fn parse_u64(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .or_else(|| value.as_f64().map(|n| n as u64))
}

fn container_from_name(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    let token = lower.split(',').next().unwrap_or(&lower).trim();
    match token {
        "matroska" | "mkv" => "MKV".into(),
        "webm" => "WEBM".into(),
        "mov" | "mp4" | "m4a" | "m4v" | "3gp" | "3g2" | "mj2" | "isom" => "MP4".into(),
        "mpegts" | "ts" | "m2ts" | "mts" => "TS".into(),
        "avi" => "AVI".into(),
        "mpeg" | "mpg" => "MPEG".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn resolution_label(width: u32, height: u32) -> String {
    if width >= 3840 || height >= 2160 {
        "4K UHD".into()
    } else if width >= 2560 || height >= 1440 {
        "1440p".into()
    } else if width >= 1920 || height >= 1080 {
        "1080p".into()
    } else if width >= 1280 || height >= 720 {
        "720p".into()
    } else if height > 0 {
        format!("{height}p")
    } else if width > 0 {
        format!("{width}×?")
    } else {
        String::new()
    }
}

fn bit_depth(stream: &Value, pix_fmt: &str) -> u8 {
    if let Some(bits) = parse_u64(stream.get("bits_per_raw_sample")) {
        if bits > 0 {
            return bits.min(16) as u8;
        }
    }
    let lower = pix_fmt.to_ascii_lowercase();
    if lower.contains("12") {
        12
    } else if lower.contains("10") {
        10
    } else if lower.is_empty() {
        8
    } else {
        8
    }
}

fn hdr_label(color_transfer: &str, stream: &Value) -> String {
    let transfer = color_transfer.to_ascii_lowercase();
    if transfer == "smpte2084" {
        return "HDR10".into();
    }
    if transfer == "arib-std-b67" {
        return "HLG".into();
    }
    if let Some(side) = stream.get("side_data_list").and_then(|v| v.as_array()) {
        for item in side {
            let kind = item
                .get("side_data_type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if kind.contains("dovi") || kind.contains("dolby") {
                return "HDR10".into();
            }
            if kind.contains("mastering display") || kind.contains("content light") {
                return "HDR10".into();
            }
        }
    }
    "SDR".into()
}

fn stream_fps(stream: &Value) -> f64 {
    for key in ["avg_frame_rate", "r_frame_rate"] {
        if let Some(raw) = stream.get(key).and_then(|v| v.as_str()) {
            if let Some(fps) = parse_ratio(raw) {
                if fps > 0.0 {
                    return (fps * 1000.0).round() / 1000.0;
                }
            }
        }
    }
    0.0
}

fn parse_ratio(raw: &str) -> Option<f64> {
    if let Some((num, den)) = raw.split_once('/') {
        let num: f64 = num.parse().ok()?;
        let den: f64 = den.parse().ok()?;
        if den == 0.0 {
            None
        } else {
            Some(num / den)
        }
    } else {
        raw.parse().ok()
    }
}

fn geek_channel_layout(channels: u32, layout: Option<&str>) -> String {
    if let Some(layout) = layout {
        let lower = layout.to_ascii_lowercase();
        if lower.contains("7.1") {
            return "7.1".into();
        }
        if lower.contains("6.1") {
            return "6.1".into();
        }
        if lower.contains("5.1") {
            return "5.1".into();
        }
        if lower.contains("stereo") {
            return "2.0".into();
        }
        if lower.contains("mono") {
            return "1.0".into();
        }
    }
    match channels {
        1 => "1.0".into(),
        2 => "2.0".into(),
        6 => "5.1".into(),
        7 => "6.1".into(),
        8 => "7.1".into(),
        0 => String::new(),
        n => format!("{n}.0"),
    }
}

fn subtitle_format(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "subrip" | "srt" => "SRT".into(),
        "ass" => "ASS".into(),
        "ssa" => "SSA".into(),
        "webvtt" | "vtt" => "VTT".into(),
        "hdmv_pgs_subtitle" | "pgssub" => "PGS".into(),
        "dvd_subtitle" | "dvdsub" => "DVD".into(),
        "mov_text" => "TX3G".into(),
        other => other.to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn etiquetas_y_pistas_desde_ffprobe() {
        let probe = json!({
            "format": { "duration": "12.5" },
            "streams": [
                { "index": 0, "codec_type": "video", "codec_name": "h264", "width": 1280, "height": 720 },
                { "index": 1, "codec_type": "audio", "codec_name": "ac3", "channels": 6, "tags": { "language": "jpn" } },
                { "index": 2, "codec_type": "audio", "codec_name": "aac", "channels": 2, "tags": { "language": "spa", "title": "Latino" } },
                { "index": 3, "codec_type": "subtitle", "codec_name": "subrip", "tags": { "language": "spa" } },
                { "index": 4, "codec_type": "subtitle", "codec_name": "hdmv_pgs_subtitle", "tags": { "language": "eng" } }
            ]
        });
        let tracks = tracks_from_probe(&probe);
        let video = tracks.video.unwrap();
        assert_eq!(video.codec, "h264");
        assert_eq!(video.width, 1280);
        assert_eq!(video.resolution_label, "720p");
        assert_eq!(video.hdr, "SDR");
        assert_eq!(tracks.audio_tracks.len(), 2);
        assert_eq!(tracks.audio_tracks[0].label, "Japonés · AC3 5.1");
        assert_eq!(tracks.audio_tracks[0].channel_layout, "5.1");
        assert_eq!(tracks.audio_tracks[1].label, "Español · AAC estéreo · Latino");
        assert_eq!(tracks.audio_tracks[1].channel_layout, "2.0");
        assert_eq!(tracks.subtitle_tracks.len(), 2);
        assert_eq!(tracks.subtitle_tracks[0].source, "embedded");
        assert_eq!(tracks.subtitle_tracks[0].format, "SRT");
        assert_eq!(tracks.subtitle_tracks[1].format, "PGS");
        assert!(tracks.subtitle_tracks[0].playable);
        assert!(!tracks.subtitle_tracks[1].playable);
        assert!(tracks.subtitle_tracks[1].label.contains("imagen PGS/DVD, no texto"));
        assert_eq!(tracks.duration_secs, 12.5);
    }

    #[test]
    fn ficha_tecnica_desde_ffprobe() {
        let probe = json!({
            "format": {
                "duration": "7200.5",
                "size": "67000000000",
                "bit_rate": "54200000",
                "format_name": "matroska,webm"
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "profile": "Main 10",
                    "width": 3840,
                    "height": 2160,
                    "pix_fmt": "yuv420p10le",
                    "bits_per_raw_sample": "10",
                    "color_transfer": "smpte2084",
                    "color_primaries": "bt2020",
                    "color_space": "bt2020nc",
                    "avg_frame_rate": "24000/1001",
                    "bit_rate": "48000000"
                },
                {
                    "index": 1,
                    "codec_type": "audio",
                    "codec_name": "dts",
                    "profile": "DTS-HD MA",
                    "channels": 8,
                    "channel_layout": "7.1",
                    "sample_rate": "48000",
                    "bit_rate": "4500000",
                    "tags": { "language": "spa", "title": "Castellano" }
                },
                {
                    "index": 2,
                    "codec_type": "subtitle",
                    "codec_name": "ass",
                    "tags": { "language": "spa", "title": "Completos" }
                }
            ]
        });
        let tracks = tracks_from_probe(&probe);
        assert_eq!(tracks.container, "MKV");
        assert_eq!(tracks.file_size_bytes, 67_000_000_000);
        assert_eq!(tracks.total_bitrate_bps, 54_200_000);
        let video = tracks.video.unwrap();
        assert_eq!(video.resolution_label, "4K UHD");
        assert_eq!(video.profile, "Main 10");
        assert_eq!(video.bit_depth, 10);
        assert_eq!(video.hdr, "HDR10");
        assert!((video.fps - 23.976).abs() < 0.01);
        assert_eq!(video.pix_fmt, "yuv420p10le");
        assert_eq!(tracks.audio_tracks[0].channel_layout, "7.1");
        assert_eq!(tracks.audio_tracks[0].sample_rate, 48000);
        assert_eq!(tracks.audio_tracks[0].profile, "DTS-HD MA");
        assert_eq!(tracks.subtitle_tracks[0].format, "ASS");
        assert_eq!(tracks.subtitle_tracks[0].codec, "ass");
    }

    #[test]
    fn remux_copia_aac_y_convierte_ac3() {
        let path = Path::new("/nas/peli.mkv");
        let copy = remux_args(path, 1, "aac", "LC", 12.5);
        assert!(copy.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(copy.windows(2).any(|w| w == ["-c:a", "copy"]));
        assert!(copy.iter().any(|arg| arg == "0:a:1"));
        assert!(copy.windows(2).any(|w| w == ["-ss", "12.500"]));
        assert!(copy.iter().any(|arg| arg.contains("frag_keyframe")));
        assert!(copy.iter().any(|arg| arg == "-nostats"));
        assert!(copy.iter().any(|arg| arg == "+genpts+discardcorrupt"));
        assert!(copy.windows(2).any(|w| w == ["-max_muxing_queue_size", "4096"]));
        assert!(copy.windows(2).any(|w| w == ["-avoid_negative_ts", "make_zero"]));
        assert!(copy.windows(2).any(|w| w == ["-flush_packets", "1"]));
        assert!(copy.windows(2).any(|w| w == ["-max_interleave_delta", "0"]));
        let ac3 = remux_args(path, 0, "ac3", "", 0.0);
        assert!(ac3.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(!ac3.iter().any(|arg| arg == "-ss"));
        let he = remux_args(path, 0, "aac", "HE-AAC", 0.0);
        assert!(he.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(he.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(he.windows(2).any(|w| w == ["-profile:a", "aac_low"]));
        assert!(!he.windows(2).any(|w| w == ["-c:a", "copy"]));
        let hev2 = remux_args(path, 0, "aac", "HE-AACv2", 0.0);
        assert!(hev2.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(!browser_audio_copy_profile("aac", "HE-AAC"));
        assert!(browser_audio_copy_profile("aac", "LC"));
        assert!(browser_audio_copy("aac"));
        assert!(browser_audio_copy_profile("aac", ""));
        assert!(browser_audio_copy_profile("aac", "unknown"));
    }

    #[test]
    fn perfil_webos_omite_flags_agresivos_y_recodifica_aac_desconocido() {
        let path = Path::new("/nas/peli.mkv");
        let normal = remux_args(path, 0, "aac", "LC", 0.0);
        assert!(normal.windows(2).any(|w| w == ["-thread_queue_size", "1024"]));
        assert!(normal.windows(2).any(|w| w == ["-flush_packets", "1"]));
        assert!(normal.windows(2).any(|w| w == ["-max_interleave_delta", "0"]));
        assert!(normal.windows(2).any(|w| w == ["-c:a", "copy"]));

        let webos = remux_args_webos(path, 0, "aac", "LC", 12.0);
        assert!(webos.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(webos.windows(2).any(|w| w == ["-ss", "12.000"]));
        assert!(!webos.iter().any(|arg| arg == "-thread_queue_size"));
        assert!(!webos.iter().any(|arg| arg == "-flush_packets"));
        assert!(!webos.iter().any(|arg| arg == "-max_interleave_delta"));
        assert!(webos.windows(2).any(|w| w == ["-c:a", "copy"]));

        let unknown = remux_args_webos(path, 0, "aac", "unknown", 0.0);
        assert!(unknown.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(unknown.windows(2).any(|w| w == ["-profile:a", "aac_low"]));
        assert!(!unknown.windows(2).any(|w| w == ["-c:a", "copy"]));
        let empty = remux_args_webos(path, 0, "aac", "", 0.0);
        assert!(empty.windows(2).any(|w| w == ["-profile:a", "aac_low"]));
        let he = remux_args_webos(path, 0, "aac", "HE-AAC", 0.0);
        assert!(he.windows(2).any(|w| w == ["-profile:a", "aac_low"]));
        assert!(!webos_audio_copy_profile("aac", ""));
        assert!(!webos_audio_copy_profile("aac", "unknown"));
        assert!(webos_audio_copy_profile("aac", "LC"));

        let soft = software_args_webos(path, 0, 4.0);
        assert!(!soft.iter().any(|arg| arg == "-flush_packets"));
        assert!(soft.windows(2).any(|w| w == ["-c:v", "libx264"]));
        let still_default = software_args(path, 0, 4.0);
        assert!(still_default.windows(2).any(|w| w == ["-flush_packets", "1"]));
        assert!(still_default.windows(2).any(|w| w == ["-thread_queue_size", "1024"]));
    }

    #[test]
    fn hls_remux_annexb_hvc1_y_transcode() {
        let path = Path::new("/nas/peli.mkv");
        let playlist = Path::new("/tmp/openlist-descargas-hls/s1/index.m3u8");
        let h264 = hls_args(path, 0, 0.0, "h264", false, playlist, "seg_%05d.ts");
        assert!(h264.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(h264.windows(2).any(|w| w == ["-bsf:v", "h264_mp4toannexb"]));
        assert!(h264.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(h264.windows(2).any(|w| w == ["-f", "hls"]));
        assert!(h264.windows(2).any(|w| w == ["-hls_time", "4"]));
        assert!(h264.windows(2).any(|w| w == ["-hls_list_size", "0"]));
        assert!(h264.iter().any(|arg| arg == "independent_segments"));
        assert!(h264.iter().any(|arg| arg == "seg_%05d.ts"));
        let hevc = hls_args(path, 1, 8.0, "hevc", false, playlist, "seg_%05d.ts");
        assert!(hevc.windows(2).any(|w| w == ["-bsf:v", "hevc_mp4toannexb"]));
        assert!(hevc.windows(2).any(|w| w == ["-tag:v", "hvc1"]));
        assert!(hevc.windows(2).any(|w| w == ["-ss", "8.000"]));
        let soft = hls_args(path, 0, 0.0, "hevc", true, playlist, "seg_%05d.ts");
        assert!(soft.windows(2).any(|w| w == ["-c:v", "libx264"]));
        assert!(soft.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
        assert!(soft.windows(2).any(|w| w == ["-profile:v", "high"]));
        assert!(soft.windows(2).any(|w| w == ["-level", "4.1"]));
        assert!(!soft.iter().any(|arg| arg == "hevc_mp4toannexb"));
        let rewritten = rewrite_hls_playlist("#EXTM3U\n#EXTINF:4.0,\nseg_00000.ts\n", "abc123");
        assert!(rewritten.contains("seg_00000.ts?token=abc123"));
        assert!(rewritten.contains("#EXTINF:4.0,"));
        assert!(hls_segment_name_ok("seg_00000.ts"));
        assert!(!hls_segment_name_ok("../seg_00000.ts"));
        assert!(!hls_segment_name_ok("index.m3u8"));
    }

    #[test]
    fn modos_de_stream_y_fallback() {
        assert_eq!(StreamMode::parse(None), StreamMode::Remux);
        assert_eq!(StreamMode::parse(Some("auto-transcode")), StreamMode::Vaapi);
        assert_eq!(StreamMode::parse(Some("software")), StreamMode::Software);
        let soft = software_args(Path::new("/nas/peli.mkv"), 0, 0.0);
        assert!(soft.windows(2).any(|w| w == ["-c:v", "libx264"]));
        assert!(soft.iter().any(|arg| arg == "ultrafast"));
        let vaapi = vaapi_args(Path::new("/nas/peli.mkv"), 0, 0.0);
        assert!(vaapi.iter().any(|arg| arg == "h264_vaapi"));
        assert!(vaapi.iter().any(|arg| arg == VAAPI_DEVICE));
    }

    #[test]
    fn detecta_subtitulos_externos_por_nombre_base() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("Capitulo.mkv");
        fs::write(&video, b"x").unwrap();
        fs::write(dir.path().join("Capitulo.srt"), b"1").unwrap();
        fs::write(dir.path().join("Capitulo.es.vtt"), b"WEBVTT").unwrap();
        fs::write(dir.path().join("Capitulo.ass"), b"[Script Info]").unwrap();
        fs::write(dir.path().join("Otro.srt"), b"1").unwrap();
        let tracks = external_subtitles(&video);
        let names: Vec<_> = tracks.iter().filter_map(|t| t.file.clone()).collect();
        assert_eq!(names, vec!["Capitulo.ass", "Capitulo.es.vtt", "Capitulo.srt"]);
        assert!(tracks.iter().all(|t| t.source == "external"));
        assert!(resolve_external_subtitle(&video, "../Capitulo.srt").is_err());
    }

    #[test]
    fn desplaza_subtitulos_al_saltar_el_stream() {
        let vtt = b"WEBVTT\n\n00:00:00.000 --> 00:00:04.000\nUno\n\n00:00:04.000 --> 00:00:08.000\nDos\n";
        let shifted = String::from_utf8(shift_webvtt(vtt, 4.5)).unwrap();
        assert!(shifted.contains("Dos"));
        assert!(!shifted.contains("Uno"));
        assert!(shifted.contains("00:00:00.000 --> 00:00:03.500"));
    }

    #[test]
    fn limpia_ass_a_webvtt_valido() {
        let raw = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\n{\\an8}{\\pos(10,20)}Hola\\Nmundo\n\n00:00:05.000 --> 00:00:06.000\n{\\p1}m 0 0 l 10 0{\\p0}\n\n00:00:08.000 --> 00:00:07.000\ncorrupto\n\n00:00:09.000 --> 00:00:12.500\n{\\fnArial}{\\c&H00FFFF&}Adios\\hfin\n";
        let cleaned = String::from_utf8(normalize_webvtt(raw.as_bytes())).unwrap();
        assert!(cleaned.starts_with("WEBVTT\n\n"), "{cleaned}");
        assert!(cleaned.contains("Hola\nmundo"), "{cleaned}");
        assert!(cleaned.contains("Adios fin"), "{cleaned}");
        assert!(!cleaned.contains("{\\an8}"), "{cleaned}");
        assert!(!cleaned.contains("{\\p1}"), "{cleaned}");
        assert!(!cleaned.contains("corrupto"), "{cleaned}");
        assert!(!cleaned.contains("m 0 0 l 10 0"), "{cleaned}");
        assert!(cleaned.contains("00:00:01.000 --> 00:00:04.000"), "{cleaned}");
        assert!(cleaned.contains("00:00:09.000 --> 00:00:12.500"), "{cleaned}");
    }

    #[test]
    fn limpia_dibujos_ass_mezclados_y_capas_invisibles() {
        let raw = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\n{\\p1}m 0 0 l 40 0{\\p0}Hola\n\n00:00:03.000 --> 00:00:05.000\n{\\alpha&HFF&}Oculto\n\n00:00:05.000 --> 00:00:07.000\nVisible\nVisible\n\n00:00:06.000 --> 00:00:08.000\nVisible\n";
        let cleaned = String::from_utf8(normalize_webvtt(raw.as_bytes())).unwrap();
        assert!(cleaned.contains("Hola"), "{cleaned}");
        assert!(!cleaned.contains("m 0 0"), "{cleaned}");
        assert!(!cleaned.contains("Oculto"), "{cleaned}");
        assert_eq!(cleaned.matches("Visible").count(), 1, "{cleaned}");
        assert!(cleaned.contains("00:00:01.000 --> 00:00:03.000"), "{cleaned}");
    }

    #[test]
    fn respeta_bloques_style_e_identificadores_vtt() {
        let raw = "WEBVTT\n\nSTYLE\n::cue { color: lime }\n\nintro\n00:00:01.000 --> 00:00:02.000\nUno\n\nsegunda\n00:00:03.000 --> 00:00:04.000\nDos\n";
        let cleaned = String::from_utf8(normalize_webvtt(raw.as_bytes())).unwrap();
        assert!(cleaned.contains("Uno"), "{cleaned}");
        assert!(cleaned.contains("Dos"), "{cleaned}");
        assert!(!cleaned.contains("STYLE"), "{cleaned}");
        assert!(!cleaned.contains("::cue"), "{cleaned}");
        assert!(!cleaned.contains("intro"), "{cleaned}");
        assert!(!cleaned.contains("segunda"), "{cleaned}");
        let uno = cleaned.find("Uno").unwrap();
        let dos_time = cleaned.find("00:00:03.000").unwrap();
        assert!(uno < dos_time, "{cleaned}");
    }

    #[test]
    fn offset_de_subtitulos_sigue_el_inicio_del_video_seleccionado() {
        let mut tracks = tracks_from_probe(&serde_json::json!({
            "format": { "start_time": "0.000000", "duration": "10" },
            "streams": [
                { "index": 0, "codec_type": "video", "codec_name": "h264", "start_time": "2.000000", "width": 320, "height": 240 },
                { "index": 1, "codec_type": "audio", "codec_name": "aac", "start_time": "2.000000", "channels": 2 },
                { "index": 2, "codec_type": "audio", "codec_name": "aac", "start_time": "0.000000", "channels": 2 },
                { "index": 3, "codec_type": "subtitle", "codec_name": "subrip", "start_time": "0.000000" }
            ]
        }));
        assert!((subtitle_sync_offset(&tracks, 0, "embedded", 0) - 2.0).abs() < 0.001);
        tracks.video.as_mut().unwrap().start_time = 3.0;
        tracks.audio_tracks[0].start_time = 3.0;
        tracks.subtitle_tracks[0].start_time = 1.0;
        tracks.start_time = 3.0;
        assert!((subtitle_sync_offset(&tracks, 0, "embedded", 0) - 2.0).abs() < 0.001);
        tracks.video.as_mut().unwrap().start_time = 10.0;
        tracks.audio_tracks[0].start_time = 10.0;
        tracks.subtitle_tracks[0].start_time = 10.0;
        tracks.start_time = 10.0;
        assert_eq!(subtitle_sync_offset(&tracks, 0, "embedded", 0), 0.0);
        let shifted = String::from_utf8(align_webvtt(
            b"WEBVTT\n\n00:00:04.000 --> 00:00:05.000\nCue\n",
            2.0,
        ))
        .unwrap();
        assert!(shifted.contains("00:00:02.000 --> 00:00:03.000"), "{shifted}");
    }
}
