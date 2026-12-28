mod common;

use common::mock::{spawn_mock, MockConfig};
use openlist_descargas::models::AuthMode;
use openlist_descargas::openlist::OpenListClient;

#[tokio::test]
async fn invitado_lista_raiz_y_subcarpeta() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let client = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    client.authenticate().await.unwrap();
    let root = client.list_all("/", "", false).await.unwrap();
    let names: Vec<_> = root.entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"docs"));
    assert!(names.contains(&"readme.txt"));
    assert!(names.contains(&"privado"));

    let docs = client.list_all("/docs", "", false).await.unwrap();
    let names: Vec<_> = docs.entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"guia.txt"));
    assert!(names.contains(&"nested"));
}

#[tokio::test]
async fn login_con_usuario_y_token() {
    let mut cfg = MockConfig::with_sample_tree();
    cfg.guest_enabled = false;
    let mock = spawn_mock(cfg).await;

    let guest = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    let err = guest.list("/", "", false).await.unwrap_err();
    assert!(err.is_auth(), "{err}");

    let user = OpenListClient::new(
        &mock.base_url,
        AuthMode::Password {
            username: "admin".into(),
            password: "secreto".into(),
            otp_code: String::new(),
        },
    )
    .unwrap();
    let me = user.authenticate().await.unwrap();
    assert_eq!(me.username, "admin");
    let listed = user.list_all("/", "", false).await.unwrap();
    assert!(!listed.entries.is_empty());

    let token = OpenListClient::new(
        &mock.base_url,
        AuthMode::Token {
            token: "jwt-token-prueba".into(),
        },
    )
    .unwrap();
    token.authenticate().await.unwrap();
    let got = token.get("/readme.txt", "").await.unwrap();
    assert_eq!(got.entry.name, "readme.txt");
    assert!(!got.raw_url.is_empty());
}

#[tokio::test]
async fn carpeta_con_contrasena() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let client = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    client.authenticate().await.unwrap();
    let err = client.list("/privado", "", false).await.unwrap_err();
    assert!(err.is_folder_password(), "{err}");
    let ok = client.list("/privado", "clave", false).await.unwrap();
    assert_eq!(ok.entries.len(), 1);
    assert_eq!(ok.entries[0].name, "secreto.bin");
}

#[tokio::test]
async fn paginacion_recorre_paginas() {
    let mut cfg = MockConfig::with_sample_tree();
    cfg.page_size_cap = Some(2);
    let mock = spawn_mock(cfg).await;
    let client = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    client.authenticate().await.unwrap();
    let listed = client.list_all("/", "", false).await.unwrap();
    assert!(
        listed.entries.len() >= 4,
        "debía reunir todas las páginas, obtuvo {}",
        listed.entries.len()
    );
}

#[tokio::test]
async fn login_incorrecto() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let client = OpenListClient::new(
        &mock.base_url,
        AuthMode::Password {
            username: "admin".into(),
            password: "mala".into(),
            otp_code: String::new(),
        },
    )
    .unwrap();
    let err = client.authenticate().await.unwrap_err();
    let msg = err.to_string().to_lowercase();
    assert!(msg.contains("invalid") || msg.contains("401") || err.is_auth());
}
