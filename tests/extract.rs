use openlist_descargas::engine::{wait_until, DownloadManager};
use openlist_descargas::extract::{
    classify_name, extract_with_passwords, extract_with_preferred_password, safe_join,
    waiting_for_parts, ArchiveRole, ExtractError,
};
use openlist_descargas::models::{DownloadQueue, DownloadTask, ExtractStatus, TaskStatus};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::vault;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tempfile::tempdir;

fn write_zip(path: &Path, password: Option<&str>) {
    let dir = path.parent().unwrap();
    let payload = dir.join("hola.txt");
    fs::write(&payload, b"contenido de prueba").unwrap();
    let mut cmd = Command::new("zip");
    cmd.current_dir(dir).arg("-j");
    if let Some(password) = password {
        cmd.args(["-P", password]);
    }
    cmd.arg(path.file_name().unwrap()).arg("hola.txt");
    let status = cmd.status().expect("zip");
    assert!(status.success(), "zip falló");
    let _ = fs::remove_file(payload);
}

#[test]
fn zip_sin_clave_se_descomprime() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("plano.zip");
    write_zip(&archive, None);
    let dest = dir.path().join("plano");
    extract_with_passwords(&archive, &dest, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("hola.txt")).unwrap(),
        "contenido de prueba"
    );
}

#[test]
fn zip_con_clave_necesita_la_boveda() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("secreto.zip");
    write_zip(&archive, Some("clave-buena"));
    let dest = dir.path().join("secreto");
    let err = extract_with_passwords(&archive, &dest, &[]).unwrap_err();
    assert!(matches!(err, ExtractError::NeedsPassword));
    extract_with_passwords(&archive, &dest, &["otra".into(), "clave-buena".into()]).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("hola.txt")).unwrap(),
        "contenido de prueba"
    );
}

#[test]
fn zip_slip_no_escribe_fuera() {
    assert!(safe_join(Path::new("/tmp/destino"), "../fuera.txt").is_err());
    let dir = tempdir().unwrap();
    let archive = dir.path().join("slip.zip");
    let status = Command::new("python3")
        .args([
            "-c",
            "import zipfile,sys; z=zipfile.ZipFile(sys.argv[1],'w'); z.writestr('../fuera.txt','no'); z.close()",
            archive.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let dest = dir.path().join("salida");
    let result = extract_with_passwords(&archive, &dest, &[]);
    assert!(result.is_err(), "un zip slip no debe aceptarse");
    assert!(!dir.path().join("fuera.txt").exists());
}

#[test]
fn partes_rar_esperan_y_las_secundarias_no_son_principales() {
    assert!(matches!(
        classify_name("pack.part2.rar"),
        Some(ArchiveRole::Secondary { .. })
    ));
    let dir = tempdir().unwrap();
    let part1 = dir.path().join("pack.part1.rar");
    fs::write(&part1, b"x").unwrap();
    assert!(waiting_for_parts(
        &part1,
        &["pack.part1.rar".into(), "pack.part2.rar".into()]
    ));
}

fn write_rar(path: &Path, password: Option<&str>, volume: Option<&str>) -> bool {
    let dir = path.parent().unwrap();
    let payload = dir.join("hola-rar.txt");
    fs::write(&payload, b"contenido rar de prueba").unwrap();
    let big = dir.join("bloque.bin");
    fs::write(&big, vec![7u8; 90 * 1024]).unwrap();
    let mut cmd = Command::new("rar");
    cmd.current_dir(dir).args(["a", "-m0", "-ep"]);
    if let Some(password) = password {
        cmd.arg(format!("-hp{password}"));
    }
    if let Some(volume) = volume {
        cmd.arg(format!("-v{volume}"));
    }
    cmd.arg(path.file_name().unwrap())
        .arg("hola-rar.txt")
        .arg("bloque.bin");
    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    let _ = fs::remove_file(payload);
    let _ = fs::remove_file(big);
    ok
}

#[test]
fn rar_multipart_con_clave_se_descomprime_con_unrar() {
    if !std::path::Path::new("/usr/bin/rar").is_file() || !std::path::Path::new("/usr/bin/unrar").is_file()
    {
        return;
    }
    let dir = tempdir().unwrap();
    let archive = dir.path().join("obra.rar");
    assert!(write_rar(&archive, Some("clave rara"), Some("40k")));
    let part1 = dir.path().join("obra.part1.rar");
    assert!(part1.exists(), "rar debía crear obra.part1.rar");
    let dest = dir.path().join("salida");
    extract_with_preferred_password(&part1, &dest, Some("clave rara"), &[]).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("hola-rar.txt")).unwrap(),
        "contenido rar de prueba"
    );
}

#[test]
fn rar_clave_incorrecta_y_parte_faltante_no_se_confunden() {
    if !std::path::Path::new("/usr/bin/rar").is_file() || !std::path::Path::new("/usr/bin/unrar").is_file()
    {
        return;
    }
    let dir = tempdir().unwrap();
    let archive = dir.path().join("obra.rar");
    assert!(write_rar(&archive, Some("clave buena"), Some("40k")));
    let part1 = dir.path().join("obra.part1.rar");
    let dest = dir.path().join("mala");
    let err = extract_with_preferred_password(&part1, &dest, Some("otra"), &[]).unwrap_err();
    assert!(matches!(err, ExtractError::NeedsPassword), "{err}");

    fs::remove_file(dir.path().join("obra.part2.rar")).unwrap();
    let dest = dir.path().join("falta");
    let err = extract_with_preferred_password(&part1, &dest, Some("clave buena"), &[]).unwrap_err();
    let text = err.to_string();
    assert!(
        !matches!(err, ExtractError::NeedsPassword),
        "una parte faltante no debe parecer un fallo de contraseña: {text}"
    );
    assert!(
        text.to_lowercase().contains("parte") || text.to_lowercase().contains("volume"),
        "{text}"
    );
}

#[test]
fn seven_z_si_hay_herramienta() {
    let dir = tempdir().unwrap();
    let payload = dir.path().join("nota.txt");
    fs::write(&payload, b"siete").unwrap();
    let archive = dir.path().join("nota.7z");
    let status = Command::new("7z")
        .args(["a", archive.to_str().unwrap(), payload.to_str().unwrap()])
        .status();
    if status.map(|s| s.success()).unwrap_or(false) {
        let dest = dir.path().join("nota");
        extract_with_passwords(&archive, &dest, &[]).unwrap();
        assert!(dest.join("nota.txt").exists() || dest.join("nota").join("nota.txt").exists());
    }
}

#[tokio::test]
async fn reintenta_descompresion_despues_de_agregar_clave() {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let dest = dir.path().join("hdd");
    fs::create_dir_all(&dest).unwrap();
    let archive = dest.join("secreto.zip");
    write_zip(&archive, Some("abrete"));

    let mut config = openlist_descargas::persist::load_config(&paths);
    config.default_auto_extract = true;
    openlist_descargas::persist::save_config(&paths, &config).unwrap();

    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let mut queue = DownloadQueue::new("HDD", dest.clone());
    queue.paused = true;
    queue.auto_extract = Some(true);
    let mut task = DownloadTask::new(
        "/secreto.zip".into(),
        "secreto.zip".into(),
        10,
        String::new(),
        String::new(),
    );
    task.status = TaskStatus::Completed;
    task.downloaded = 10;
    queue.tasks.push(task);
    let queue_id = manager.create_queue(queue);
    let task_id = manager.queue(queue_id).unwrap().tasks[0].id;

    let needed = wait_until(&manager, queue_id, Duration::from_secs(8), |queue| {
        queue.tasks[0].extract_status == ExtractStatus::NeedsPassword
    })
    .await;
    assert!(needed, "debía pedir contraseña");

    vault::add_password(&paths, "Series", "abrete").unwrap();
    assert!(manager.retry_extract(queue_id, task_id));
    let done = wait_until(&manager, queue_id, Duration::from_secs(8), |queue| {
        queue.tasks[0].extract_status == ExtractStatus::Done
    })
    .await;
    assert!(done, "debía descomprimir al reintentar");
    let path = manager.queue(queue_id).unwrap().tasks[0]
        .extract_path
        .clone()
        .unwrap();
    assert!(path.join("hola.txt").exists());
}
