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
