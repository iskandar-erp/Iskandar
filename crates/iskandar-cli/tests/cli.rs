//! Contrato del binario con scripts y agentes: códigos de salida y qué va
//! a stdout y qué a stderr.

use std::process::{Command, Output};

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
