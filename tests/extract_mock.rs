use openlist_descargas::extract::{
    extract_with_preferred_password, unrar_extract_args, ExtractError,
};
use std::fs;
use tempfile::tempdir;

#[test]
fn mock_unrar_tiene_prioridad_y_distingue_errores() {
    let dir = tempdir().unwrap();
    let tools = dir.path().join("tools");
    fs::create_dir_all(&tools).unwrap();
    let log = dir.path().join("args.log");
    let unrar = tools.join("unrar");
    fs::write(
        &unrar,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nif [ \"$1\" = lb ]; then echo hola.txt; exit 0; fi\ncase \"$*\" in\n  *obra.part1.rar*)\n    dest=\"\"\n    for arg in \"$@\"; do dest=\"$arg\"; done\n    case \"$dest\" in */) ;; *) echo 'No files to extract'; exit 10 ;; esac\n    if printf '%s' \"$*\" | grep -q -- '-pclave-buena'; then\n      mkdir -p \"${{dest%/}}\"\n      echo ok > \"${{dest%/}}/hola.txt\"\n      exit 0\n    fi\n    if printf '%s' \"$*\" | grep -q -- '-pfalta'; then\n      echo 'Cannot find volume obra.part2.rar'\n      exit 3\n    fi\n    echo 'Incorrect password'\n    exit 11\n    ;;\n  *) echo 'Cannot open the file as archive'; exit 2 ;;\nesac\n",
            log.display()
        ),
    )
    .unwrap();
    let seven = tools.join("7z");
    fs::write(
        &seven,
        "#!/bin/sh\necho '7z no debe ejecutarse para rar' >&2\nexit 2\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&unrar, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&seven, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let archive = dir.path().join("obra.part1.rar");
    fs::write(&archive, b"rar").unwrap();
    let dest = dir.path().join("salida");
    std::env::set_var("OPENLIST_EXTRACT_TOOLS", &tools);
    let result = extract_with_preferred_password(&archive, &dest, Some("clave-buena"), &[]);
    let args = fs::read_to_string(&log).unwrap_or_default();
    result.unwrap();
    assert!(args.lines().any(|line| line == "-pclave-buena"), "{args}");
    assert!(args.lines().any(|line| line.ends_with("salida/")), "{args}");
    assert_eq!(fs::read_to_string(dest.join("hola.txt")).unwrap().trim(), "ok");

    let err = extract_with_preferred_password(&archive, &dir.path().join("mala"), Some("otra"), &[])
        .unwrap_err();
    assert!(matches!(err, ExtractError::NeedsPassword), "{err}");
    let err = extract_with_preferred_password(&archive, &dir.path().join("falta"), Some("falta"), &[])
        .unwrap_err();
    std::env::remove_var("OPENLIST_EXTRACT_TOOLS");
    assert!(!matches!(err, ExtractError::NeedsPassword), "{err}");
    assert!(err.to_string().to_lowercase().contains("parte"), "{err}");

    let built = unrar_extract_args(&archive, &dest, None);
    assert_eq!(built[1], "-p-");
}
