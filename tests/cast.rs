use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use openlist_descargas::cast::{
    decode_cast_frame, dlna_set_and_play, encode_cast_message, load_payload, parse_media_renderer,
    soap_play, soap_set_av_transport_uri, CastMessage,
};
use parking_lot::Mutex;
use std::sync::Arc;

const RENDERER_XML: &str = r#"<?xml version="1.0"?>
<root>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Salón LG</friendlyName>
    <UDN>uuid:tv-salon</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/AVTransport/control</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;

#[derive(Clone, Default)]
struct Seen {
    bodies: Arc<Mutex<Vec<String>>>,
    actions: Arc<Mutex<Vec<String>>>,
}

async fn avtransport(
    State(seen): State<Seen>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    seen.bodies.lock().push(String::from_utf8_lossy(&body).into_owned());
    if let Some(action) = headers.get("soapaction").and_then(|v| v.to_str().ok()) {
        seen.actions.lock().push(action.to_string());
    }
    StatusCode::OK
}

#[tokio::test]
async fn dlna_xml_soap_y_mock_avtransport() {
    let device = parse_media_renderer(RENDERER_XML, "http://192.168.1.15:1400/desc.xml").unwrap();
    assert_eq!(device.name, "Salón LG");
    assert_eq!(
        device.control_url.as_deref(),
        Some("http://192.168.1.15:1400/AVTransport/control")
    );

    let uri = "http://192.168.1.92:8090/api/v1/cast/stream/abc/peli.mp4";
    let set = soap_set_av_transport_uri(uri, "meta");
    let play = soap_play();
    assert!(set.contains("SetAVTransportURI"));
    assert!(play.contains("Play"));

    let seen = Seen::default();
    let app = Router::new()
        .route("/AVTransport/control", post(avtransport))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let control = format!("http://{addr}/AVTransport/control");
    dlna_set_and_play(&control, uri, "video/mp4", "Peli")
        .await
        .unwrap();
    let bodies = seen.bodies.lock().clone();
    let actions = seen.actions.lock().clone();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].contains("SetAVTransportURI"));
    assert!(bodies[0].contains(uri));
    assert!(bodies[1].contains("<u:Play"));
    assert!(actions.iter().any(|action| action.contains("SetAVTransportURI")));
    assert!(actions.iter().any(|action| action.contains("#Play")));
}

#[test]
fn cast_v2_frame_y_load_json() {
    let payload = load_payload(
        "http://192.168.1.92:8090/api/v1/cast/stream/abc/peli.mp4",
        "video/mp4",
        "Peli",
        3,
    );
    assert!(payload.contains("\"type\":\"LOAD\""));
    assert!(payload.contains("\"streamType\":\"BUFFERED\""));
    assert!(payload.contains("video/mp4"));
    let message = CastMessage {
        source_id: "sender-1".into(),
        destination_id: "receiver-0".into(),
        namespace: "urn:x-cast:com.google.cast.media".into(),
        payload_utf8: payload,
    };
    let frame = encode_cast_message(&message);
    let decoded = decode_cast_frame(&frame).unwrap();
    assert_eq!(decoded, message);
}
