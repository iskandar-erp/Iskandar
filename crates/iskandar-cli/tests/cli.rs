//! Contrato del binario con scripts y agentes: códigos de salida y qué va
//! a stdout y qué a stderr.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};

use serde_json::{json, Value};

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

/// Una sesión MCP con el binario real. Exige que cada línea de stdout sea un
/// mensaje: un log ahí rompería al cliente.
struct SesionMcp {
    hijo: Child,
    entrada: ChildStdin,
    salida: BufReader<ChildStdout>,
    ultimo_id: u64,
}

impl SesionMcp {
    fn abrir(args: &[&str]) -> Self {
        let mut hijo = Command::new(env!("CARGO_BIN_EXE_iskandar"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut sesion = Self {
            entrada: hijo.stdin.take().unwrap(),
            salida: BufReader::new(hijo.stdout.take().unwrap()),
            hijo,
            ultimo_id: 0,
        };
        sesion.pedir(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "prueba", "version": "1"}
            }),
        );
        sesion.enviar(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        sesion
    }

    fn enviar(&mut self, mensaje: Value) {
        writeln!(self.entrada, "{mensaje}").unwrap();
    }

    fn pedir(&mut self, metodo: &str, params: Value) -> Value {
        self.ultimo_id += 1;
        let id = self.ultimo_id;
        self.enviar(json!({"jsonrpc": "2.0", "id": id, "method": metodo, "params": params}));
        let mut linea = String::new();
        self.salida.read_line(&mut linea).unwrap();
        let mut respuesta: Value = serde_json::from_str(&linea).expect(&linea);
        assert_eq!(respuesta["id"], id, "{linea}");
        respuesta["result"].take()
    }

    fn usar(&mut self, herramienta: &str, argumentos: Value) -> Value {
        self.pedir(
            "tools/call",
            json!({"name": herramienta, "arguments": argumentos}),
        )
    }

    /// El cliente MCP termina la sesión cerrando stdin.
    fn cerrar(mut self) -> Option<i32> {
        drop(self.entrada);
        self.hijo.wait().unwrap().code()
    }
}

#[test]
fn mcp_solo_ofrece_herramientas_de_lectura() {
    let mut mcp = SesionMcp::abrir(&["mcp", "--demo"]);
    let lista = mcp.pedir("tools/list", json!({}));
    let herramientas = lista["tools"].as_array().unwrap();
    let mut nombres: Vec<_> = herramientas
        .iter()
        .map(|h| h["name"].as_str().unwrap())
        .collect();
    nombres.sort();
    assert_eq!(
        nombres,
        [
            "auditar",
            "buscar_articulos",
            "buscar_clientes",
            "esquema",
            "estado"
        ]
    );
    for h in herramientas {
        assert_eq!(h["annotations"]["readOnlyHint"], true, "{h}");
    }

    let estado = mcp.usar("estado", json!({}));
    assert_eq!(
        estado["structuredContent"]["providers"][0]["provider"],
        "demo"
    );
    let columnas = mcp.usar("esquema", json!({"provider": "demo", "tabla": "clientes"}));
    assert_eq!(
        columnas["structuredContent"]["columnas"][0]["nombre"],
        "CLIENTE_ID"
    );
    let auditoria = mcp.usar("auditar", json!({"provider": "demo"}));
    assert_eq!(
        auditoria["structuredContent"]["findings"][0]["id"],
        "F-DEMO-EJEMPLO"
    );
    assert_eq!(mcp.cerrar(), Some(0));
}

/// Lo que ve el agente llega al proveedor del modelo.
#[test]
fn mcp_omite_los_datos_personales_salvo_que_se_pidan() {
    let consulta = json!({"provider": "demo", "texto": "peña"});

    let mut mcp = SesionMcp::abrir(&["mcp", "--demo"]);
    let r = mcp.usar("buscar_clientes", consulta.clone());
    let clientes = &r["structuredContent"]["clientes"];
    assert_eq!(
        clientes,
        &json!([{"id": 3, "nombre": "Ferretería Peña e Hijos", "moneda": "MXN"}])
    );
    // Decirlo evita que el agente concluya que el cliente no tiene RFC.
    let omitido = r["structuredContent"]["omitido"].as_str().unwrap();
    assert!(
        omitido.contains("--datos-personales") && omitido.contains("buscar por"),
        "{omitido}"
    );
    let todo = r.to_string();
    assert!(
        !todo.contains("XAXX") && !todo.contains("example.com"),
        "{todo}"
    );

    let mut mcp = SesionMcp::abrir(&["mcp", "--demo", "--datos-personales"]);
    let r = mcp.usar("buscar_clientes", consulta);
    let r = &r["structuredContent"];
    assert_eq!(r["clientes"][0]["id_fiscal"]["valor"], "XAXX010101000");
    assert_eq!(r["clientes"][0]["email"], "cliente3@example.com");
    assert!(r.get("omitido").is_none());
}

#[test]
fn mcp_dice_si_hay_mas_resultados() {
    let mut mcp = SesionMcp::abrir(&["mcp", "--demo"]);
    let mut pagina = json!(1);
    let mut nombres = Vec::new();
    while !pagina.is_null() {
        let r = mcp.usar(
            "buscar_articulos",
            json!({"provider": "demo", "limite": 3, "pagina": pagina}),
        );
        let r = &r["structuredContent"];
        let articulos = r["articulos"].as_array().unwrap();
        nombres.extend(
            articulos
                .iter()
                .map(|a| a["nombre"].as_str().unwrap().to_string()),
        );
        pagina = r["siguiente_pagina"].clone();
    }
    assert_eq!(nombres.len(), 4, "{nombres:?}");
}

/// El agente solo puede corregirse si lee qué salió mal.
#[test]
fn mcp_explica_los_errores_al_agente() {
    let mut mcp = SesionMcp::abrir(&["mcp", "--demo"]);
    let mut falla = |herramienta: &str, argumentos: Value, esperado: &str| {
        let r = mcp.usar(herramienta, argumentos);
        assert_eq!(r["isError"], true, "{r}");
        assert!(
            r["content"][0]["text"].as_str().unwrap().contains(esperado),
            "{r}"
        );
    };
    falla("buscar_clientes", json!({"provider": "sap"}), "sap");
    falla(
        "esquema",
        json!({"provider": "demo", "tabla": "NO_EXISTE"}),
        "NO_EXISTE",
    );
    falla(
        "buscar_clientes",
        json!({"provider": "demo", "limite": 500}),
        "limite",
    );
    falla(
        "buscar_articulos",
        json!({"provider": "demo", "pagina": 0}),
        "pagina",
    );
}
