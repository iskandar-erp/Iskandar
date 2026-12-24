//! Contrato del binario con scripts y agentes: códigos de salida y qué va
//! a stdout y qué a stderr.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Output, Stdio};

fn iskandar(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_iskandar")).args(args).output().unwrap()
}

#[test]
fn argumentos_invalidos_salen_con_1_y_no_con_2() {
    let out = iskandar(&["audit", "--no-existe"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
}

#[test]
fn ayuda_sale_con_0_por_stdout() {
    let out = iskandar(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!out.stdout.is_empty());
}

#[test]
fn un_error_con_json_deja_stdout_vacio() {
    let out = iskandar(&["--config", "no-existe.toml", "test", "--provider", "x", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no-existe.toml"));
}

#[test]
fn init_solo_escribe_la_password_si_se_la_dan() {
    let dir = std::env::temp_dir().join(format!("iskandar-init-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let generar = |nombre: &str, extra: &[&str]| -> toml::Table {
        let path = dir.join(nombre);
        let _ = std::fs::remove_file(&path);
        let mut args = vec!["--config", path.to_str().unwrap(), "init"];
        args.extend(extra);
        assert_eq!(iskandar(&args).status.code(), Some(0));
        std::fs::read_to_string(&path).unwrap().parse().unwrap()
    };

    let sin = generar("sin.toml", &[]);
    assert!(sin["providers"]["microsip"].get("password").is_none());

    let con = generar("con.toml", &["--password", r#"a"b\c"#]);
    assert_eq!(con["providers"]["microsip"]["password"].as_str(), Some(r#"a"b\c"#));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn los_mensajes_no_duplican_la_palabra_error() {
    let path = std::env::temp_dir().join(format!("iskandar-err-{}.toml", std::process::id()));
    // Sección sin los campos requeridos: en Windows el core responde "error
    // de configuración: ..."; en otras plataformas el provider no existe.
    std::fs::write(&path, "[providers.microsip]\n").unwrap();
    let out = iskandar(&["--config", path.to_str().unwrap(), "test", "--provider", "microsip"]);
    std::fs::remove_file(&path).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.starts_with("error"), "{stderr}");
    assert!(!stderr.starts_with("error: error"), "{stderr}");
}

/// Un script o un agente no tiene terminal: la TUI lo dejaría esperando.
#[test]
fn sin_terminal_nunca_se_abre_la_tui() {
    // `output()` conecta stdout a un pipe.
    let sin_subcomando = iskandar(&["--url", "http://127.0.0.1:1"]);
    assert_eq!(sin_subcomando.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&sin_subcomando.stdout).contains("Usage"));

    let tui = iskandar(&["tui", "--demo"]);
    assert_eq!(tui.status.code(), Some(1));
    assert!(tui.stdout.is_empty());
    assert!(String::from_utf8_lossy(&tui.stderr).contains("--json"));
}

/// Quien arranca el servidor por SSH le da los secretos por stdin, y si se
/// corta la sesión no debe quedar un proceso huérfano.
#[test]
fn serve_recibe_secretos_por_stdin_y_termina_al_cerrarse() {
    let path = std::env::temp_dir().join(format!("iskandar-sec-{}.toml", std::process::id()));
    std::fs::write(&path, "[providers.demo]\n").unwrap();
    let mut hijo = Command::new(env!("CARGO_BIN_EXE_iskandar"))
        .args(["--config", path.to_str().unwrap(), "serve", "--port", "0", "--secretos-stdin"])
        .env_remove("ISKANDAR_API_TOKEN")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = hijo.stdin.take().unwrap();
    stdin.write_all(b"ISKANDAR_API_TOKEN=valor-secreto\n\n").unwrap();

    let mut lineas = BufReader::new(hijo.stderr.take().unwrap()).lines().map(Result::unwrap);
    let mut log = String::new();
    let url = loop {
        let linea = lineas.next().unwrap_or_else(|| panic!("no arrancó:\n{log}"));
        log.push_str(&linea);
        if let Some((_, url)) = linea.split_once("escuchando en ") {
            break url.trim().to_string();
        }
    };
    // Por defecto solo escucha en este equipo.
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let cliente = Command::new(env!("CARGO_BIN_EXE_iskandar"))
        .args(["--url", &url, "test", "--provider", "demo"])
        .env("ISKANDAR_API_TOKEN", "valor-secreto")
        .output()
        .unwrap();
    assert_eq!(cliente.status.code(), Some(0));

    drop(stdin);
    log.extend(lineas);
    assert_eq!(hijo.wait().unwrap().code(), Some(0));
    assert!(!log.contains("valor-secreto"));
    std::fs::remove_file(&path).unwrap();
}
