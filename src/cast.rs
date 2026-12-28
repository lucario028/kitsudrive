//! Emisión DLNA (UPnP MediaRenderer) y Chromecast (Cast v2) desde el NAS.

use parking_lot::Mutex;
use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket as StdUdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::time::timeout;

const STREAM_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const DISCOVER_TIMEOUT: Duration = Duration::from_millis(2500);
const CAST_APP: &str = "CC1AD845";
const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";

#[derive(Debug, Clone, Serialize)]
pub struct CastDevice {
    pub id: String,
    pub name: String,
    pub device_type: String,
    pub host: String,
    pub port: u16,
    pub control_url: Option<String>,
    pub rendering_url: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StreamSession {
    pub path: PathBuf,
    pub filename: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Serialize)]
pub struct CastStatus {
    pub active: bool,
    pub device_type: Option<String>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub path: Option<String>,
    pub title: Option<String>,
    pub state: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub volume: Option<u8>,
    pub stream_url: Option<String>,
}

impl Default for CastStatus {
    fn default() -> Self {
        Self {
            active: false,
            device_type: None,
            device_id: None,
            device_name: None,
            path: None,
            title: None,
            state: "stopped".into(),
            position: None,
            duration: None,
            volume: None,
            stream_url: None,
        }
    }
}

#[derive(Clone)]
enum SessionKind {
    Dlna {
        control_url: String,
        rendering_url: Option<String>,
    },
    Chromecast {
        commands: mpsc::UnboundedSender<CastCommand>,
    },
}

struct ActiveSession {
    kind: SessionKind,
    status: CastStatus,
    cast_id: String,
}

enum CastCommand {
    Play,
    Pause,
    Stop,
    Seek(f64),
    Volume(u8),
    Status(tokio::sync::oneshot::Sender<CastStatus>),
}

pub struct CastHub {
    streams: Mutex<HashMap<String, StreamSession>>,
    session: Mutex<Option<ActiveSession>>,
    listen_port: AtomicU16,
}

impl CastHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(HashMap::new()),
            session: Mutex::new(None),
            listen_port: AtomicU16::new(0),
        })
    }

    pub fn set_listen_port(&self, port: u16) {
        self.listen_port.store(port, Ordering::SeqCst);
    }

    pub fn listen_port(&self) -> u16 {
        self.listen_port.load(Ordering::SeqCst)
    }

    pub fn open_stream(&self, path: PathBuf, filename: String) -> String {
        self.purge_expired();
        let mut bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut bytes);
        let cast_id = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.streams.lock().insert(
            cast_id.clone(),
            StreamSession {
                path,
                filename,
                expires_at: Instant::now() + STREAM_TTL,
            },
        );
        cast_id
    }

    pub fn lookup_stream(&self, cast_id: &str, filename: &str) -> Option<StreamSession> {
        self.purge_expired();
        let streams = self.streams.lock();
        let session = streams.get(cast_id)?;
        if session.filename != filename {
            return None;
        }
        if Instant::now() >= session.expires_at {
            return None;
        }
        Some(session.clone())
    }

    pub fn revoke_stream(&self, cast_id: &str) {
        self.streams.lock().remove(cast_id);
    }

    pub fn revoke_all_streams(&self) {
        self.streams.lock().clear();
    }

    pub fn expire_all_for_test(&self) {
        let mut streams = self.streams.lock();
        for session in streams.values_mut() {
            session.expires_at = Instant::now() - Duration::from_secs(1);
        }
    }

    fn purge_expired(&self) {
        let now = Instant::now();
        self.streams
            .lock()
            .retain(|_, session| now < session.expires_at);
    }

    pub fn stream_url(&self, host: &str, cast_id: &str, filename: &str) -> String {
        let ip = lan_ip_toward(host);
        let port = self.listen_port();
        let encoded = urlencoding::encode(filename);
        format!("http://{ip}:{port}/api/v1/cast/stream/{cast_id}/{encoded}")
    }

    pub async fn play(
        &self,
        path_rel: String,
        file_path: PathBuf,
        filename: String,
        device_type: &str,
        device_id: Option<String>,
        device_name: Option<String>,
        control_url: Option<String>,
        rendering_url: Option<String>,
        host: Option<String>,
        port: Option<u16>,
        title: Option<String>,
        mime: &str,
    ) -> Result<CastStatus, String> {
        self.stop().await.ok();
        let cast_id = self.open_stream(file_path, filename.clone());
        let target_host = host.clone().unwrap_or_default();
        let stream_url = self.stream_url(&target_host, &cast_id, &filename);
        let title = title.unwrap_or_else(|| filename.clone());
        let started = self
            .start_device(
                device_type,
                control_url,
                rendering_url,
                host,
                port,
                &stream_url,
                mime,
                &title,
            )
            .await;
        let kind = match started {
            Ok(kind) => kind,
            Err(err) => {
                self.revoke_stream(&cast_id);
                return Err(err);
            }
        };
        let status = CastStatus {
            active: true,
            device_type: Some(device_type.to_string()),
            device_id,
            device_name,
            path: Some(path_rel),
            title: Some(title),
            state: "playing".into(),
            position: Some(0.0),
            duration: None,
            volume: None,
            stream_url: Some(stream_url),
        };
        *self.session.lock() = Some(ActiveSession {
            kind,
            status: status.clone(),
            cast_id,
        });
        Ok(status)
    }

    async fn start_device(
        &self,
        device_type: &str,
        control_url: Option<String>,
        rendering_url: Option<String>,
        host: Option<String>,
        port: Option<u16>,
        stream_url: &str,
        mime: &str,
        title: &str,
    ) -> Result<SessionKind, String> {
        match device_type {
            "dlna" => {
                let control = match control_url {
                    Some(url) if !url.trim().is_empty() => url,
                    _ => {
                        let host = host.clone().ok_or_else(|| {
                            "Falta la IP o la URL de control del televisor DLNA".to_string()
                        })?;
                        let device = probe_dlna(&host, port.unwrap_or(1400)).await?;
                        device
                            .control_url
                            .ok_or_else(|| "El televisor no expone AVTransport".to_string())?
                    }
                };
                dlna_set_and_play(&control, stream_url, mime, title).await?;
                Ok(SessionKind::Dlna {
                    control_url: control,
                    rendering_url,
                })
            }
            "chromecast" => {
                let host = host.ok_or_else(|| "Falta la IP del Chromecast".to_string())?;
                let port = port.unwrap_or(8009);
                let commands = start_chromecast(&host, port, stream_url, mime, title).await?;
                Ok(SessionKind::Chromecast { commands })
            }
            other => Err(format!("Tipo de dispositivo desconocido: {other}")),
        }
    }

    pub async fn control(
        &self,
        action: &str,
        seek: Option<f64>,
        volume: Option<u8>,
    ) -> Result<CastStatus, String> {
        if action == "stop" {
            self.stop().await?;
            return Ok(self.status_snapshot());
        }
        let kind = {
            let session = self.session.lock();
            session
                .as_ref()
                .map(|active| active.kind.clone())
                .ok_or_else(|| "No hay una emisión activa".to_string())?
        };
        match action {
            "play" => match &kind {
                SessionKind::Dlna { control_url, .. } => dlna_play(control_url).await?,
                SessionKind::Chromecast { commands } => {
                    commands
                        .send(CastCommand::Play)
                        .map_err(|_| "La sesión Chromecast se cerró".to_string())?;
                }
            },
            "pause" => match &kind {
                SessionKind::Dlna { control_url, .. } => dlna_pause(control_url).await?,
                SessionKind::Chromecast { commands } => {
                    commands
                        .send(CastCommand::Pause)
                        .map_err(|_| "La sesión Chromecast se cerró".to_string())?;
                }
            },
            "seek" => {
                let seconds = seek.ok_or_else(|| "Falta la posición en segundos".to_string())?;
                match &kind {
                    SessionKind::Dlna { control_url, .. } => dlna_seek(control_url, seconds).await?,
                    SessionKind::Chromecast { commands } => {
                        commands
                            .send(CastCommand::Seek(seconds))
                            .map_err(|_| "La sesión Chromecast se cerró".to_string())?;
                    }
                }
            }
            "volume" => {
                let level = volume.ok_or_else(|| "Falta el volumen".to_string())?;
                if level > 100 {
                    return Err("El volumen va de 0 a 100".into());
                }
                match &kind {
                    SessionKind::Dlna {
                        rendering_url,
                        control_url,
                        ..
                    } => {
                        let url = rendering_url
                            .clone()
                            .unwrap_or_else(|| rendering_from_avtransport(control_url));
                        dlna_volume(&url, level).await?;
                    }
                    SessionKind::Chromecast { commands } => {
                        commands
                            .send(CastCommand::Volume(level))
                            .map_err(|_| "La sesión Chromecast se cerró".to_string())?;
                    }
                }
            }
            other => return Err(format!("Acción desconocida: {other}")),
        }
        {
            let mut session = self.session.lock();
            if let Some(active) = session.as_mut() {
                match action {
                    "play" => active.status.state = "playing".into(),
                    "pause" => active.status.state = "paused".into(),
                    "seek" => active.status.position = seek,
                    "volume" => active.status.volume = volume,
                    _ => {}
                }
            }
        }
        self.refresh_status().await
    }

    pub async fn stop(&self) -> Result<(), String> {
        let previous = self.session.lock().take();
        if let Some(active) = previous {
            match active.kind {
                SessionKind::Dlna { control_url, .. } => {
                    let _ = dlna_stop(&control_url).await;
                }
                SessionKind::Chromecast { commands } => {
                    let _ = commands.send(CastCommand::Stop);
                }
            }
            self.revoke_stream(&active.cast_id);
        } else {
            self.revoke_all_streams();
        }
        Ok(())
    }

    pub async fn refresh_status(&self) -> Result<CastStatus, String> {
        let snapshot = {
            let session = self.session.lock();
            session.as_ref().map(|active| {
                (
                    active.kind.clone(),
                    active.status.clone(),
                    active.cast_id.clone(),
                )
            })
        };
        let Some((kind, mut status, _)) = snapshot else {
            return Ok(CastStatus::default());
        };
        match kind {
            SessionKind::Dlna { control_url, .. } => {
                if let Ok((state, position, duration)) = dlna_position(&control_url).await {
                    status.state = state;
                    status.position = position;
                    status.duration = duration;
                    status.active = status.state != "stopped";
                }
            }
            SessionKind::Chromecast { commands } => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                if commands.send(CastCommand::Status(tx)).is_ok() {
                    if let Ok(Ok(remote)) = timeout(Duration::from_secs(2), rx).await {
                        status.state = remote.state;
                        status.position = remote.position.or(status.position);
                        status.duration = remote.duration.or(status.duration);
                        status.volume = remote.volume.or(status.volume);
                        status.active = status.state != "stopped";
                    }
                }
            }
        }
        if let Some(active) = self.session.lock().as_mut() {
            active.status = status.clone();
        }
        Ok(status)
    }

    pub fn status_snapshot(&self) -> CastStatus {
        self.session
            .lock()
            .as_ref()
            .map(|active| active.status.clone())
            .unwrap_or_default()
    }
}

pub fn lan_ip_toward(host: &str) -> IpAddr {
    let target = if host.trim().is_empty() {
        "1.1.1.1".to_string()
    } else {
        host.trim().to_string()
    };
    if let Ok(sock) = StdUdpSocket::bind("0.0.0.0:0") {
        if sock.connect((target.as_str(), 9)).is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if !addr.ip().is_loopback() && !addr.ip().is_unspecified() {
                    return addr.ip();
                }
            }
        }
    }
    first_non_loopback().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn first_non_loopback() -> Option<IpAddr> {
    let sock = StdUdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() {
        None
    } else {
        Some(ip)
    }
}

pub async fn discover_devices() -> Vec<CastDevice> {
    let (dlna, chromecast) = tokio::join!(discover_dlna(), discover_chromecast());
    let mut devices = dlna;
    for device in chromecast {
        if !devices.iter().any(|existing| {
            existing.device_type == device.device_type && existing.host == device.host
        }) {
            devices.push(device);
        }
    }
    devices.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    devices
}

async fn discover_dlna() -> Vec<CastDevice> {
    let mut found = HashMap::<String, String>::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return Vec::new();
    };
    let _ = sock.set_broadcast(true);
    for st in [
        "urn:schemas-upnp-org:device:MediaRenderer:1",
        "urn:schemas-upnp-org:service:AVTransport:1",
        "upnp:rootdevice",
    ] {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
        );
        let _ = sock
            .send_to(msg.as_bytes(), "239.255.255.250:1900")
            .await;
    }
    let deadline = Instant::now() + DISCOVER_TIMEOUT;
    let mut buf = vec![0u8; 2048];
    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        match timeout(remain, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                if let Some(location) = ssdp_location(&text) {
                    found.entry(location).or_insert_with(|| text.to_string());
                }
            }
            _ => break,
        }
    }
    let client = http_client();
    let mut devices = Vec::new();
    for location in found.keys() {
        if let Ok(response) = client.get(location).send().await {
            if let Ok(xml) = response.text().await {
                if let Some(device) = parse_media_renderer(&xml, location) {
                    devices.push(device);
                }
            }
        }
    }
    devices
}

pub fn ssdp_location(response: &str) -> Option<String> {
    for line in response.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("location:") {
            let value = line[line.len() - rest.len()..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub fn parse_media_renderer(xml: &str, location: &str) -> Option<CastDevice> {
    let lower = xml.to_ascii_lowercase();
    if !lower.contains("mediarenderer") && !lower.contains("avtransport") {
        return None;
    }
    let name = xml_tag(xml, "friendlyName").unwrap_or_else(|| "Televisor DLNA".into());
    let udn = xml_tag(xml, "UDN").unwrap_or_else(|| location.to_string());
    let host = host_from_url(location).unwrap_or_default();
    let port = port_from_url(location).unwrap_or(80);
    let control = service_control_url(xml, "AVTransport").map(|url| resolve_url(location, &url));
    let rendering =
        service_control_url(xml, "RenderingControl").map(|url| resolve_url(location, &url));
    if control.is_none() {
        return None;
    }
    Some(CastDevice {
        id: udn,
        name,
        device_type: "dlna".into(),
        host,
        port,
        control_url: control,
        rendering_url: rendering,
        model: xml_tag(xml, "modelName"),
    })
}

fn service_control_url(xml: &str, service: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    let needle = service.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find(&needle) {
        let idx = search_from + rel;
        let window_end = (idx + 800).min(xml.len());
        let window = &xml[idx..window_end];
        if let Some(url) = xml_tag(window, "controlURL") {
            return Some(url);
        }
        search_from = idx + needle.len();
    }
    xml_tag(xml, "controlURL")
}

fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let lower = xml.to_ascii_lowercase();
    let open_l = open.to_ascii_lowercase();
    let close_l = close.to_ascii_lowercase();
    let start = lower.find(&open_l)?;
    let after = xml[start..].find('>')? + start + 1;
    let end = lower[after..].find(&close_l)? + after;
    let value = xml_unescape(xml[after..end].trim());
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn resolve_url(base: &str, maybe_relative: &str) -> String {
    if maybe_relative.starts_with("http://") || maybe_relative.starts_with("https://") {
        return maybe_relative.to_string();
    }
    if let Ok(base) = url::Url::parse(base) {
        if let Ok(joined) = base.join(maybe_relative) {
            return joined.to_string();
        }
    }
    maybe_relative.to_string()
}

fn host_from_url(value: &str) -> Option<String> {
    url::Url::parse(value)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_string()))
}

fn port_from_url(value: &str) -> Option<u16> {
    url::Url::parse(value).ok().and_then(|url| url.port_or_known_default())
}

async fn probe_dlna(host: &str, port: u16) -> Result<CastDevice, String> {
    let client = http_client();
    let ports = [port, 1400, 49152, 7676, 8080, 80, 2869];
    let paths = [
        "/",
        "/description.xml",
        "/dmr/description.xml",
        "/DeviceDescription.xml",
        "/rootDesc.xml",
        "/xml/device_description.xml",
        "/MediaRenderer/desc.xml",
    ];
    for candidate_port in ports {
        for path in paths {
            let location = format!("http://{host}:{candidate_port}{path}");
            if let Ok(Ok(response)) = timeout(Duration::from_millis(700), client.get(&location).send()).await
            {
                if let Ok(xml) = response.text().await {
                    if let Some(device) = parse_media_renderer(&xml, &location) {
                        return Ok(device);
                    }
                }
            }
        }
    }
    // Búsqueda SSDP unicast por si el XML no está en las rutas habituales.
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await {
        let msg = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
        let _ = sock.send_to(msg.as_bytes(), (host, 1900)).await;
        let mut buf = vec![0u8; 2048];
        if let Ok(Ok((n, _))) = timeout(Duration::from_millis(900), sock.recv_from(&mut buf)).await {
            let text = String::from_utf8_lossy(&buf[..n]);
            if let Some(location) = ssdp_location(&text) {
                if let Ok(response) = client.get(&location).send().await {
                    if let Ok(xml) = response.text().await {
                        if let Some(device) = parse_media_renderer(&xml, &location) {
                            return Ok(device);
                        }
                    }
                }
            }
        }
    }
    Err(format!(
        "No se encontró un MediaRenderer DLNA en {host}. Prueba a buscar dispositivos o indica la URL de control."
    ))
}

pub fn didl_metadata(uri: &str, mime: &str, title: &str) -> String {
    let class = if mime.starts_with("audio/") {
        "object.item.audioItem.musicTrack"
    } else if mime.starts_with("image/") {
        "object.item.imageItem.photo"
    } else {
        "object.item.videoItem"
    };
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>{}</upnp:class><res protocolInfo=\"http-get:*:{}:DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000\">{}</res></item></DIDL-Lite>",
        xml_escape(title),
        class,
        xml_escape(mime),
        xml_escape(uri)
    )
}

pub fn soap_envelope(service: &str, action: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>"
    )
}

pub fn soap_set_av_transport_uri(uri: &str, metadata: &str) -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "SetAVTransportURI",
        &format!(
            "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            xml_escape(uri),
            xml_escape(metadata)
        ),
    )
}

pub fn soap_play() -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Play",
        "<InstanceID>0</InstanceID><Speed>1</Speed>",
    )
}

pub fn soap_pause() -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Pause",
        "<InstanceID>0</InstanceID>",
    )
}

pub fn soap_stop() -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Stop",
        "<InstanceID>0</InstanceID>",
    )
}

pub fn soap_seek(seconds: f64) -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Seek",
        &format!(
            "<InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>{}</Target>",
            format_hms(seconds)
        ),
    )
}

pub fn soap_get_position() -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "GetPositionInfo",
        "<InstanceID>0</InstanceID>",
    )
}

pub fn soap_get_transport() -> String {
    soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "GetTransportInfo",
        "<InstanceID>0</InstanceID>",
    )
}

fn format_hms(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn parse_hms(value: &str) -> Option<f64> {
    let parts: Vec<&str> = value.trim().split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: f64 = parts[0].parse().ok()?;
    let m: f64 = parts[1].parse().ok()?;
    let s: f64 = parts[2].parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

async fn soap_call(control_url: &str, service: &str, action: &str, body: &str) -> Result<String, String> {
    let client = http_client();
    let response = client
        .post(control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{service}#{action}\""))
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| format!("No se pudo hablar con el televisor: {e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("El televisor respondió {status}"));
    }
    Ok(text)
}

pub async fn dlna_set_and_play(
    control_url: &str,
    uri: &str,
    mime: &str,
    title: &str,
) -> Result<(), String> {
    let metadata = didl_metadata(uri, mime, title);
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "SetAVTransportURI",
        &soap_set_av_transport_uri(uri, &metadata),
    )
    .await?;
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Play",
        &soap_play(),
    )
    .await?;
    Ok(())
}

async fn dlna_play(control_url: &str) -> Result<(), String> {
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Play",
        &soap_play(),
    )
    .await
    .map(|_| ())
}

async fn dlna_pause(control_url: &str) -> Result<(), String> {
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Pause",
        &soap_pause(),
    )
    .await
    .map(|_| ())
}

async fn dlna_stop(control_url: &str) -> Result<(), String> {
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Stop",
        &soap_stop(),
    )
    .await
    .map(|_| ())
}

async fn dlna_seek(control_url: &str, seconds: f64) -> Result<(), String> {
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Seek",
        &soap_seek(seconds),
    )
    .await
    .map(|_| ())
}

async fn dlna_volume(control_url: &str, volume: u8) -> Result<(), String> {
    let body = soap_envelope(
        "urn:schemas-upnp-org:service:RenderingControl:1",
        "SetVolume",
        &format!(
            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{volume}</DesiredVolume>"
        ),
    );
    soap_call(
        control_url,
        "urn:schemas-upnp-org:service:RenderingControl:1",
        "SetVolume",
        &body,
    )
    .await
    .map(|_| ())
}

async fn dlna_position(control_url: &str) -> Result<(String, Option<f64>, Option<f64>), String> {
    let transport = soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "GetTransportInfo",
        &soap_get_transport(),
    )
    .await
    .unwrap_or_default();
    let position_xml = soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "GetPositionInfo",
        &soap_get_position(),
    )
    .await
    .unwrap_or_default();
    let state = match xml_tag(&transport, "CurrentTransportState")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .as_str()
    {
        "PLAYING" | "TRANSITIONING" => "playing",
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => "paused",
        _ => "stopped",
    };
    let position = xml_tag(&position_xml, "RelTime").and_then(|value| parse_hms(&value));
    let duration = xml_tag(&position_xml, "TrackDuration").and_then(|value| parse_hms(&value));
    Ok((state.into(), position, duration))
}

fn rendering_from_avtransport(control_url: &str) -> String {
    control_url
        .replace("AVTransport", "RenderingControl")
        .replace("avtransport", "RenderingControl")
}

async fn discover_chromecast() -> Vec<CastDevice> {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return Vec::new();
    };
    let query = mdns_query("_googlecast._tcp.local");
    let _ = sock.send_to(&query, "224.0.0.251:5353").await;
    let deadline = Instant::now() + DISCOVER_TIMEOUT;
    let mut packets = Vec::new();
    let mut buf = vec![0u8; 4096];
    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        match timeout(remain, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => packets.push(buf[..n].to_vec()),
            _ => break,
        }
    }
    parse_chromecast_packets(&packets)
}

pub fn mdns_query(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes()); // id
    out.extend_from_slice(&0u16.to_be_bytes()); // flags
    out.extend_from_slice(&1u16.to_be_bytes()); // qd
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    encode_dns_name(&mut out, name);
    out.extend_from_slice(&12u16.to_be_bytes()); // PTR
    out.extend_from_slice(&0x8001u16.to_be_bytes()); // QU + IN
    out
}

fn encode_dns_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
}

pub fn parse_chromecast_packets(packets: &[Vec<u8>]) -> Vec<CastDevice> {
    let mut ptrs = Vec::new();
    let mut srv: HashMap<String, (u16, String)> = HashMap::new();
    let mut txt: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut addrs: HashMap<String, String> = HashMap::new();
    for packet in packets {
        parse_dns_packet(packet, &mut ptrs, &mut srv, &mut txt, &mut addrs);
    }
    let mut devices = Vec::new();
    let names = if ptrs.is_empty() {
        srv.keys().cloned().collect::<Vec<_>>()
    } else {
        ptrs
    };
    for instance in names {
        let Some((port, target)) = srv.get(&instance).cloned() else {
            continue;
        };
        let host = addrs
            .get(&target)
            .cloned()
            .or_else(|| addrs.get(&instance).cloned())
            .unwrap_or_default();
        if host.is_empty() {
            continue;
        }
        let records = txt.get(&instance).cloned().unwrap_or_default();
        let name = records
            .get("fn")
            .cloned()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| instance.split('.').next().unwrap_or("Chromecast").to_string());
        let id = records
            .get("id")
            .cloned()
            .unwrap_or_else(|| format!("{host}:{port}"));
        devices.push(CastDevice {
            id,
            name,
            device_type: "chromecast".into(),
            host,
            port: if port == 0 { 8009 } else { port },
            control_url: None,
            rendering_url: None,
            model: records.get("md").cloned(),
        });
    }
    devices
}

fn parse_dns_packet(
    packet: &[u8],
    ptrs: &mut Vec<String>,
    srv: &mut HashMap<String, (u16, String)>,
    txt: &mut HashMap<String, HashMap<String, String>>,
    addrs: &mut HashMap<String, String>,
) {
    if packet.len() < 12 {
        return;
    }
    let qd = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    let an = u16::from_be_bytes([packet[6], packet[7]]) as usize;
    let ns = u16::from_be_bytes([packet[8], packet[9]]) as usize;
    let ar = u16::from_be_bytes([packet[10], packet[11]]) as usize;
    let mut offset = 12;
    for _ in 0..qd {
        let Some((_, next)) = read_dns_name(packet, offset) else {
            return;
        };
        offset = next + 4;
        if offset > packet.len() {
            return;
        }
    }
    for _ in 0..(an + ns + ar) {
        let Some((name, next)) = read_dns_name(packet, offset) else {
            return;
        };
        offset = next;
        if offset + 10 > packet.len() {
            return;
        }
        let rtype = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
        let rdlen = u16::from_be_bytes([packet[offset + 8], packet[offset + 9]]) as usize;
        offset += 10;
        if offset + rdlen > packet.len() {
            return;
        }
        let rdata_at = offset;
        match rtype {
            12 => {
                if let Some((ptr, _)) = read_dns_name(packet, rdata_at) {
                    if !ptrs.iter().any(|existing| existing == &ptr) {
                        ptrs.push(ptr);
                    }
                }
            }
            33 if rdlen >= 6 => {
                let port = u16::from_be_bytes([packet[rdata_at + 4], packet[rdata_at + 5]]);
                if let Some((target, _)) = read_dns_name(packet, rdata_at + 6) {
                    srv.insert(name.clone(), (port, target));
                }
            }
            16 => {
                txt.insert(name.clone(), parse_txt(&packet[rdata_at..rdata_at + rdlen]));
            }
            1 if rdlen == 4 => {
                addrs.insert(
                    name.clone(),
                    format!(
                        "{}.{}.{}.{}",
                        packet[rdata_at],
                        packet[rdata_at + 1],
                        packet[rdata_at + 2],
                        packet[rdata_at + 3]
                    ),
                );
            }
            _ => {}
        }
        offset += rdlen;
    }
}

fn parse_txt(data: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut i = 0;
    while i < data.len() {
        let len = data[i] as usize;
        i += 1;
        if i + len > data.len() {
            break;
        }
        let item = String::from_utf8_lossy(&data[i..i + len]);
        if let Some((key, value)) = item.split_once('=') {
            map.insert(key.to_string(), value.to_string());
        }
        i += len;
    }
    map
}

fn read_dns_name(packet: &[u8], mut offset: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut jumped = false;
    let mut end = offset;
    let mut hops = 0;
    loop {
        if offset >= packet.len() || hops > 10 {
            return None;
        }
        let len = packet[offset];
        if len == 0 {
            if !jumped {
                end = offset + 1;
            }
            break;
        }
        if len & 0xC0 == 0xC0 {
            if offset + 1 >= packet.len() {
                return None;
            }
            let pointer = (((len as usize) & 0x3F) << 8) | packet[offset + 1] as usize;
            if !jumped {
                end = offset + 2;
            }
            offset = pointer;
            jumped = true;
            hops += 1;
            continue;
        }
        offset += 1;
        let len = len as usize;
        if offset + len > packet.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&packet[offset..offset + len]).into_owned());
        offset += len;
        if !jumped {
            end = offset;
        }
    }
    Some((labels.join("."), end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastMessage {
    pub source_id: String,
    pub destination_id: String,
    pub namespace: String,
    pub payload_utf8: String,
}

pub fn encode_cast_message(message: &CastMessage) -> Vec<u8> {
    let mut payload = Vec::new();
    write_varint_field(&mut payload, 1, 0); // CASTV2_1_0
    write_string_field(&mut payload, 2, &message.source_id);
    write_string_field(&mut payload, 3, &message.destination_id);
    write_string_field(&mut payload, 4, &message.namespace);
    write_varint_field(&mut payload, 5, 0); // STRING
    write_string_field(&mut payload, 6, &message.payload_utf8);
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    frame
}

pub fn decode_cast_frame(frame: &[u8]) -> Result<CastMessage, String> {
    if frame.len() < 4 {
        return Err("trama Cast demasiado corta".into());
    }
    let len = u32::from_be_bytes(frame[0..4].try_into().unwrap()) as usize;
    if frame.len() < 4 + len {
        return Err("trama Cast incompleta".into());
    }
    decode_cast_payload(&frame[4..4 + len])
}

pub fn decode_cast_payload(payload: &[u8]) -> Result<CastMessage, String> {
    let mut i = 0;
    let mut source_id = String::new();
    let mut destination_id = String::new();
    let mut namespace = String::new();
    let mut payload_utf8 = String::new();
    while i < payload.len() {
        let (key, next) = read_varint(payload, i)?;
        i = next;
        let field = key >> 3;
        let wire = key & 7;
        match wire {
            0 => {
                let (_, next) = read_varint(payload, i)?;
                i = next;
            }
            2 => {
                let (len, next) = read_varint(payload, i)?;
                i = next;
                let len = len as usize;
                if i + len > payload.len() {
                    return Err("campo Cast truncado".into());
                }
                let bytes = &payload[i..i + len];
                match field {
                    2 => source_id = String::from_utf8_lossy(bytes).into_owned(),
                    3 => destination_id = String::from_utf8_lossy(bytes).into_owned(),
                    4 => namespace = String::from_utf8_lossy(bytes).into_owned(),
                    6 => payload_utf8 = String::from_utf8_lossy(bytes).into_owned(),
                    _ => {}
                }
                i += len;
            }
            1 => i += 8,
            5 => i += 4,
            _ => return Err("tipo protobuf no soportado".into()),
        }
    }
    Ok(CastMessage {
        source_id,
        destination_id,
        namespace,
        payload_utf8,
    })
}

fn write_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    write_varint(out, (field << 3) as u64);
    write_varint(out, value);
}

fn write_string_field(out: &mut Vec<u8>, field: u32, value: &str) {
    write_varint(out, ((field << 3) | 2) as u64);
    write_varint(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn read_varint(buf: &[u8], mut i: usize) -> Result<(u64, usize), String> {
    let mut value = 0u64;
    let mut shift = 0;
    loop {
        if i >= buf.len() {
            return Err("varint truncado".into());
        }
        let byte = buf[i];
        i += 1;
        value |= ((byte & 0x7F) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok((value, i));
        }
        shift += 7;
        if shift > 63 {
            return Err("varint demasiado largo".into());
        }
    }
}

pub fn load_payload(stream_url: &str, content_type: &str, title: &str, request_id: u32) -> String {
    json!({
        "type": "LOAD",
        "requestId": request_id,
        "autoplay": true,
        "currentTime": 0,
        "media": {
            "contentId": stream_url,
            "streamType": "BUFFERED",
            "contentType": content_type,
            "metadata": { "title": title }
        }
    })
    .to_string()
}

#[derive(Debug)]
struct AcceptCastCert;

impl rustls::client::danger::ServerCertVerifier for AcceptCastCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        cast_crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn cast_crypto_provider() -> rustls::crypto::CryptoProvider {
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider()
}

async fn start_chromecast(
    host: &str,
    port: u16,
    stream_url: &str,
    mime: &str,
    title: &str,
) -> Result<mpsc::UnboundedSender<CastCommand>, String> {
    let provider = cast_crypto_provider();
    let _ = provider.clone().install_default();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptCastCert))
        .with_no_client_auth();
    config.alpn_protocols.clear();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let tcp = timeout(Duration::from_secs(4), TcpStream::connect((host, port)))
        .await
        .map_err(|_| "Tiempo de espera agotado al conectar con el Chromecast".to_string())?
        .map_err(|e| format!("No se pudo conectar al Chromecast: {e}"))?;
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .or_else(|_| rustls::pki_types::ServerName::try_from("chromecast.local".to_string()))
        .map_err(|e| e.to_string())?;
    let mut tls = timeout(Duration::from_secs(4), connector.connect(server_name, tcp))
        .await
        .map_err(|_| "Tiempo de espera agotado en TLS del Chromecast".to_string())?
        .map_err(|e| format!("TLS del Chromecast falló: {e}"))?;

    let sender = format!("sender-{}", now_millis());
    write_cast(
        &mut tls,
        &sender,
        "receiver-0",
        NS_CONNECTION,
        r#"{"type":"CONNECT"}"#,
    )
    .await?;
    write_cast(
        &mut tls,
        &sender,
        "receiver-0",
        NS_RECEIVER,
        &json!({"type":"LAUNCH","appId": CAST_APP, "requestId": 1}).to_string(),
    )
    .await?;

    let transport = wait_for_transport(&mut tls, Duration::from_secs(8)).await?;
    write_cast(
        &mut tls,
        &sender,
        &transport,
        NS_CONNECTION,
        r#"{"type":"CONNECT"}"#,
    )
    .await?;
    write_cast(
        &mut tls,
        &sender,
        &transport,
        NS_MEDIA,
        &load_payload(stream_url, mime, title, 2),
    )
    .await?;

    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut media_session_id: Option<i64> = None;
        let mut request_id = 10u32;
        let mut last_status = CastStatus {
            active: true,
            state: "playing".into(),
            ..CastStatus::default()
        };
        loop {
            tokio::select! {
                command = rx.recv() => {
                    let Some(command) = command else { break; };
                    match command {
                        CastCommand::Play => {
                            request_id += 1;
                            let payload = media_command("PLAY", request_id, media_session_id, None);
                            let _ = write_cast(&mut tls, &sender, &transport, NS_MEDIA, &payload).await;
                        }
                        CastCommand::Pause => {
                            request_id += 1;
                            let payload = media_command("PAUSE", request_id, media_session_id, None);
                            let _ = write_cast(&mut tls, &sender, &transport, NS_MEDIA, &payload).await;
                        }
                        CastCommand::Stop => {
                            request_id += 1;
                            let payload = media_command("STOP", request_id, media_session_id, None);
                            let _ = write_cast(&mut tls, &sender, &transport, NS_MEDIA, &payload).await;
                            let _ = write_cast(&mut tls, &sender, "receiver-0", NS_RECEIVER, &json!({"type":"STOP","requestId": request_id + 1}).to_string()).await;
                            break;
                        }
                        CastCommand::Seek(seconds) => {
                            request_id += 1;
                            let payload = media_command("SEEK", request_id, media_session_id, Some(seconds));
                            let _ = write_cast(&mut tls, &sender, &transport, NS_MEDIA, &payload).await;
                        }
                        CastCommand::Volume(level) => {
                            request_id += 1;
                            let payload = json!({
                                "type": "SET_VOLUME",
                                "requestId": request_id,
                                "volume": { "level": (level as f64) / 100.0 }
                            }).to_string();
                            let _ = write_cast(&mut tls, &sender, "receiver-0", NS_RECEIVER, &payload).await;
                        }
                        CastCommand::Status(reply) => {
                            request_id += 1;
                            let payload = json!({"type":"GET_STATUS","requestId": request_id}).to_string();
                            let _ = write_cast(&mut tls, &sender, &transport, NS_MEDIA, &payload).await;
                            let _ = reply.send(last_status.clone());
                        }
                    }
                }
                frame = read_cast(&mut tls) => {
                    match frame {
                        Ok(message) => {
                            if message.namespace == NS_HEARTBEAT && message.payload_utf8.contains("PING") {
                                let _ = write_cast(&mut tls, &sender, &message.source_id, NS_HEARTBEAT, r#"{"type":"PONG"}"#).await;
                            }
                            if let Ok(value) = serde_json::from_str::<Value>(&message.payload_utf8) {
                                if let Some(status) = value.get("status").and_then(|s| s.as_array()).and_then(|arr| arr.first()) {
                                    if let Some(id) = status.get("mediaSessionId").and_then(|v| v.as_i64()) {
                                        media_session_id = Some(id);
                                    }
                                    if let Some(player) = status.get("playerState").and_then(|v| v.as_str()) {
                                        last_status.state = match player {
                                            "PLAYING" | "BUFFERING" => "playing".into(),
                                            "PAUSED" => "paused".into(),
                                            _ => "stopped".into(),
                                        };
                                    }
                                    last_status.position = status.get("currentTime").and_then(|v| v.as_f64());
                                    last_status.duration = status.pointer("/media/duration").and_then(|v| v.as_f64());
                                    last_status.active = last_status.state != "stopped";
                                }
                                if let Some(level) = value.pointer("/status/volume/level").and_then(|v| v.as_f64()) {
                                    last_status.volume = Some((level * 100.0).round() as u8);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    });
    Ok(tx)
}

fn media_command(kind: &str, request_id: u32, media_session_id: Option<i64>, seek: Option<f64>) -> String {
    let mut value = json!({
        "type": kind,
        "requestId": request_id,
        "mediaSessionId": media_session_id.unwrap_or(1),
    });
    if let Some(seconds) = seek {
        value["currentTime"] = json!(seconds);
    }
    value.to_string()
}

async fn wait_for_transport<S>(tls: &mut S, wait: Duration) -> Result<String, String>
where
    S: AsyncReadExt + AsyncWriteExt + Unpin,
{
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        match timeout(remain, read_cast(tls)).await {
            Ok(Ok(message)) => {
                if message.namespace == NS_HEARTBEAT && message.payload_utf8.contains("PING") {
                    let _ = write_cast(tls, "sender-0", &message.source_id, NS_HEARTBEAT, r#"{"type":"PONG"}"#).await;
                }
                if let Ok(value) = serde_json::from_str::<Value>(&message.payload_utf8) {
                    if let Some(apps) = value.pointer("/status/applications").and_then(|v| v.as_array()) {
                        for app in apps {
                            if app.get("appId").and_then(|v| v.as_str()) == Some(CAST_APP) {
                                if let Some(transport) = app.get("transportId").and_then(|v| v.as_str()) {
                                    return Ok(transport.to_string());
                                }
                            }
                        }
                    }
                }
            }
            Ok(Err(err)) => return Err(err),
            Err(_) => break,
        }
    }
    Err("El Chromecast no lanzó el receptor de medios".into())
}

async fn write_cast<S>(
    tls: &mut S,
    source: &str,
    dest: &str,
    namespace: &str,
    payload: &str,
) -> Result<(), String>
where
    S: AsyncWriteExt + Unpin,
{
    let frame = encode_cast_message(&CastMessage {
        source_id: source.into(),
        destination_id: dest.into(),
        namespace: namespace.into(),
        payload_utf8: payload.into(),
    });
    tls.write_all(&frame)
        .await
        .map_err(|e| format!("No se pudo enviar al Chromecast: {e}"))
}

async fn read_cast<S>(tls: &mut S) -> Result<CastMessage, String>
where
    S: AsyncReadExt + Unpin,
{
    let mut len_buf = [0u8; 4];
    tls.read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("Chromecast cerró la conexión: {e}"))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > 1024 * 1024 {
        return Err("trama Cast inválida".into());
    }
    let mut payload = vec![0u8; len];
    tls.read_exact(&mut payload)
        .await
        .map_err(|e| format!("Chromecast cerró la conexión: {e}"))?;
    decode_cast_payload(&payload)
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn mime_for_cast(path: &Path) -> &'static str {
    crate_mime(path)
}

fn crate_mime(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".mp4") || name.ends_with(".m4v") {
        "video/mp4"
    } else if name.ends_with(".mkv") {
        "video/x-matroska"
    } else if name.ends_with(".webm") {
        "video/webm"
    } else if name.ends_with(".avi") {
        "video/x-msvideo"
    } else if name.ends_with(".mov") {
        "video/quicktime"
    } else if name.ends_with(".ts") || name.ends_with(".m2ts") {
        "video/mp2t"
    } else if name.ends_with(".mpg") || name.ends_with(".mpeg") {
        "video/mpeg"
    } else if name.ends_with(".mp3") {
        "audio/mpeg"
    } else if name.ends_with(".wav") {
        "audio/wav"
    } else if name.ends_with(".flac") {
        "audio/flac"
    } else if name.ends_with(".m4a") || name.ends_with(".aac") {
        "audio/mp4"
    } else if name.ends_with(".ogg") || name.ends_with(".oga") {
        "audio/ogg"
    } else if name.ends_with(".jpg") || name.ends_with(".jpeg") {
        "image/jpeg"
    } else if name.ends_with(".png") {
        "image/png"
    } else if name.ends_with(".gif") {
        "image/gif"
    } else if name.ends_with(".webp") {
        "image/webp"
    } else if name.ends_with(".bmp") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

pub fn is_castable_name(name: &str) -> bool {
    let mime = crate_mime(Path::new(name));
    mime.starts_with("video/") || mime.starts_with("audio/") || mime.starts_with("image/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const RENDERER_XML: &str = r#"<?xml version="1.0"?>
<root>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Salón LG</friendlyName>
    <modelName>OLED55</modelName>
    <UDN>uuid:tv-salon</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/AVTransport/control</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/RenderingControl/control</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;

    #[test]
    fn parsea_xml_mediarenderer() {
        let device = parse_media_renderer(RENDERER_XML, "http://192.168.1.15:1400/description.xml")
            .expect("renderer");
        assert_eq!(device.name, "Salón LG");
        assert_eq!(device.id, "uuid:tv-salon");
        assert_eq!(device.host, "192.168.1.15");
        assert_eq!(
            device.control_url.as_deref(),
            Some("http://192.168.1.15:1400/AVTransport/control")
        );
        assert_eq!(
            device.rendering_url.as_deref(),
            Some("http://192.168.1.15:1400/RenderingControl/control")
        );
    }

    #[test]
    fn soap_set_uri_y_play() {
        let metadata = didl_metadata(
            "http://192.168.1.92:8090/api/v1/cast/stream/abc/peli.mp4",
            "video/mp4",
            "Peli",
        );
        let set = soap_set_av_transport_uri(
            "http://192.168.1.92:8090/api/v1/cast/stream/abc/peli.mp4",
            &metadata,
        );
        assert!(set.contains("SetAVTransportURI"));
        assert!(set.contains("CurrentURI"));
        assert!(set.contains("video/mp4"));
        let play = soap_play();
        assert!(play.contains("<u:Play"));
        assert!(play.contains("<Speed>1</Speed>"));
    }

    #[test]
    fn cast_v2_ida_y_vuelta_con_load() {
        let payload = load_payload(
            "http://192.168.1.92:8090/api/v1/cast/stream/abc/peli.mp4",
            "video/mp4",
            "Peli",
            7,
        );
        assert!(payload.contains("\"streamType\":\"BUFFERED\""));
        assert!(payload.contains("video/mp4"));
        let message = CastMessage {
            source_id: "sender-1".into(),
            destination_id: "receiver-0".into(),
            namespace: NS_MEDIA.into(),
            payload_utf8: payload.clone(),
        };
        let frame = encode_cast_message(&message);
        assert_eq!(
            u32::from_be_bytes(frame[0..4].try_into().unwrap()) as usize,
            frame.len() - 4
        );
        let decoded = decode_cast_frame(&frame).unwrap();
        assert_eq!(decoded, message);
        assert!(decoded.payload_utf8.contains("\"type\":\"LOAD\""));
    }

    #[test]
    fn ssdp_lee_location() {
        let response = "HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.15:1400/desc.xml\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
        assert_eq!(
            ssdp_location(response).as_deref(),
            Some("http://192.168.1.15:1400/desc.xml")
        );
    }
}
