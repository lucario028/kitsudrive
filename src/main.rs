use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{self, ServeOpts};
use std::path::PathBuf;

mod app;

use app::DescargasApp;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let mut demo = false;
    let mut screenshot = None;
    let mut width = 1280.0_f32;
    let mut height = 800.0_f32;
    let mut section = None;
    let mut serve = false;
    let mut bind = "0.0.0.0:8090".to_string();
    let mut nas_root = PathBuf::from("/srv/hdds");
    let mut data_dir = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--serve" => serve = true,
            "--bind" => {
                if let Some(value) = args.next() {
                    bind = value;
                }
            }
            "--nas-root" => {
                if let Some(value) = args.next() {
                    nas_root = PathBuf::from(value);
                }
            }
            "--data-dir" => {
                data_dir = args.next().map(PathBuf::from);
            }
            "--screenshot" => {
                screenshot = args.next().map(PathBuf::from);
            }
            "--width" => {
                if let Some(value) = args.next().and_then(|v| v.parse().ok()) {
                    width = value;
                }
            }
            "--height" => {
                if let Some(value) = args.next().and_then(|v| v.parse().ok()) {
                    height = value;
                }
            }
            "--section" => {
                section = args.next();
            }
            "--help" | "-h" => {
                eprintln!(
                    "Descargas OpenList\nUso: openlist-descargas [--demo] [--screenshot RUTA.png] [--width N] [--height N] [--section explorar|colas|configuracion]\n     openlist-descargas --serve [--bind 0.0.0.0:8090] [--nas-root /srv/hdds] [--data-dir DIR]"
                );
                return Ok(());
            }
            other => {
                eprintln!("Argumento desconocido: {other}");
            }
        }
    }

    if serve {
        let paths = data_dir
            .map(StorePaths::from_data_dir)
            .unwrap_or_else(StorePaths::xdg);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("No se pudo iniciar el runtime");
        if let Err(err) = runtime.block_on(server::run(ServeOpts {
            bind,
            nas_root,
            paths,
        })) {
            eprintln!("No se pudo iniciar el servidor: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("No se pudo iniciar el runtime");
    let handle = runtime.handle().clone();
    // Mantener el runtime vivo mientras corre la interfaz.
    std::mem::forget(runtime);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([width, height])
            .with_min_inner_size([420.0, 640.0])
            .with_title("Descargas OpenList, Google Drive y KumoYami"),
        ..Default::default()
    };

    eframe::run_native(
        "Descargas OpenList, Google Drive y KumoYami",
        options,
        Box::new(move |cc| {
            Ok(Box::new(DescargasApp::new(
                cc, handle, demo, screenshot, section,
            )))
        }),
    )
}
