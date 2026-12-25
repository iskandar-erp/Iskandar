//! CLI de Iskandar.
//!
//! ```text
//! iskandar init --provider microsip --dll-path "C:\Microsip\ApiMicrosip.dll"
//! iskandar serve --port 8080
//! iskandar test --provider microsip --json
//! ```
//!
//! ## Contrato para scripts y agentes
//!
//! - El resultado va a stdout; los logs y los errores, a stderr. Con
//!   `--json`, stdout trae un único documento JSON (en ASCII, con el resto
//!   escapado como `\uXXXX`), o nada si el comando falló antes de tener un
//!   resultado.
//! - Código de salida: 0 = correcto, 1 = error (incluye argumentos
//!   inválidos, conexión fallida en `test` y tabla inexistente en
//!   `schema`), 2 = `audit` encontró
//!   hallazgos bloqueantes.

mod config;
mod operaciones;
mod salida;

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use serde::Serialize;
use tracing_subscriber::EnvFilter;

use iskandar_api::ApiState;
use iskandar_core::ProviderRegistry;

use config::{aplicar_waivers, load_config, load_waivers};
use operaciones::ConsultaEsquema;
use salida::{formatear_conexion, formatear_esquema, formatear_reporte};

/// La operación falló, o los argumentos son inválidos.
const SALIDA_ERROR: u8 = 1;
/// `audit` corrió bien y encontró hallazgos bloqueantes.
const SALIDA_BLOQUEADO: u8 = 2;

#[derive(Parser)]
#[command(
    name = "iskandar",
    version,
    about = "Integración open source de ERPs para América Latina",
    after_help = "Códigos de salida: 0 = correcto, 1 = error, 2 = `audit` con hallazgos bloqueantes.\n\
                  Con --json el resultado va a stdout; los logs y errores van a stderr."
)]
struct Cli {
    /// Archivo de configuración TOML.
    #[arg(long, global = true, default_value = "iskandar.toml")]
    config: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Genera un archivo de configuración inicial.
    Init {
        #[arg(long, default_value = "microsip")]
        provider: String,
        #[arg(long)]
        dll_path: Option<String>,
        #[arg(long, default_value = "SYSDBA")]
        usuario: String,
        /// Password de la base de datos; se escribe en el archivo generado.
        /// Si se omite, hay que darla por la variable de entorno
        /// ISKANDAR_MICROSIP_PASSWORD (recomendado: no queda en disco ni en
        /// el historial de la terminal) o agregarla al archivo.
        #[arg(long)]
        password: Option<String>,
    },
    /// Levanta el servidor HTTP con los providers configurados.
    Serve {
        /// Puerto; si se omite, usa el de la configuración (default 8080).
        #[arg(long)]
        port: Option<u16>,
    },
    /// Prueba la conexión de un provider configurado.
    Test {
        #[arg(long)]
        provider: String,
        /// Imprime el resultado como JSON.
        #[arg(long)]
        json: bool,
    },
    /// Audita al sistema al que se conecta un provider (gate hacia
    /// afuera, no una auditoría de Iskandar mismo). Exit code 2 si el
    /// reporte queda `Blocked` (hay hallazgos bloqueantes), 0 si `Clear`,
    /// 1 si la auditoría no pudo correr.
    Audit {
        #[arg(long)]
        provider: String,
        /// Imprime el reporte completo como JSON en vez del formato
        /// legible agrupado por severidad/disposición.
        #[arg(long)]
        json: bool,
    },
    /// Inspecciona el esquema de la base de datos del ERP.
    ///
    /// Sin --tabla lista todas las tablas; con --tabla describe sus columnas.
    Schema {
        #[arg(long)]
        provider: String,
        /// Nombre de la tabla a describir (p. ej. CLIENTES). Opcional.
        #[arg(long)]
        tabla: Option<String>,
        /// Junto con --tabla: en vez de describir columnas, lista los
        /// valores distintos que existen para este campo (útil para
        /// descifrar campos tipo código, p. ej. TIPO_DOCTO).
        #[arg(long)]
        valores: Option<String>,
        /// Junto con --tabla: imprime las primeras N filas reales (todas
        /// las columnas, como texto). Útil para ver el formato exacto en
        /// que la DLL devuelve fechas/decimales antes de parsearlos.
        #[arg(long)]
        muestra: Option<u32>,
        /// Imprime el resultado como JSON.
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    // stdout es solo para resultados: un log ahí invalidaría el `--json`.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // clap sale con 2 ante argumentos inválidos, que aquí significa
            // "auditoría bloqueada". `--help` y `--version` siguen en 0.
            let _ = e.print();
            return if e.use_stderr() { SALIDA_ERROR.into() } else { ExitCode::SUCCESS };
        }
    };

    match ejecutar(cli).await {
        Ok(codigo) => codigo,
        Err(e) => {
            // Varios errores del core ya empiezan con "error de ...".
            let mensaje = e.to_string();
            let prefijo = if mensaje.starts_with("error") { "" } else { "error: " };
            eprintln!("{prefijo}{mensaje}");
            SALIDA_ERROR.into()
        }
    }
}

async fn ejecutar(cli: Cli) -> Result<ExitCode, Box<dyn Error>> {
    let config = &cli.config;
    match cli.command {
        Command::Init { provider, dll_path, usuario, password } => {
            init(config, &provider, dll_path.as_deref(), &usuario, password.as_deref())?;
        }
        Command::Serve { port } => serve(config, port).await?,
        Command::Test { provider, json } => {
            let estado = operaciones::probar(&build_registry(), config, &provider).await?;
            imprimir(&estado, json, formatear_conexion)?;
            if !estado.conexion.ok {
                return Ok(SALIDA_ERROR.into());
            }
        }
        Command::Audit { provider, json } => {
            let reporte = operaciones::auditar(&build_registry(), config, &provider).await?;
            imprimir(&reporte, json, formatear_reporte)?;
            if !reporte.gate().is_clear() {
                return Ok(SALIDA_BLOQUEADO.into());
            }
        }
        Command::Schema { provider, tabla, valores, muestra, json } => {
            let consulta = ConsultaEsquema::new(tabla, valores, muestra);
            let esquema = operaciones::esquema(config, &provider, consulta).await?;
            imprimir(&esquema, json, formatear_esquema)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Escribe un resultado en stdout, como JSON o con su formato de texto.
fn imprimir<T: Serialize>(
    resultado: &T,
    json: bool,
    texto: fn(&T) -> String,
) -> Result<(), Box<dyn Error>> {
    if json {
        println!("{}", salida::json_ascii(resultado)?);
    } else {
        print!("{}", texto(resultado));
    }
    Ok(())
}

/// Providers compilados en este binario.
fn build_registry() -> ProviderRegistry {
    #[allow(unused_mut)]
    let mut registry = ProviderRegistry::new();
    #[cfg(windows)]
    registry.register(
        "microsip",
        Box::new(iskandar_microsip::MicrosipProvider::from_provider_config),
    );
    registry
}

/// Escapa un valor para insertarlo en un TOML basic string (comillas dobles).
fn toml_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn init(
    path: &Path,
    provider: &str,
    dll_path: Option<&str>,
    usuario: &str,
    password: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    if path.exists() {
        return Err(format!(
            "'{}' ya existe — edítalo directamente o bórralo primero",
            path.display()
        )
        .into());
    }
    let dll = dll_path.unwrap_or(r"C:\Microsip\ApiMicrosip.dll");
    let usuario = toml_escape(usuario);
    let password = match password {
        Some(p) => format!("password = \"{}\"", toml_escape(p)),
        // Sin default inseguro: sin contraseña, el provider no arranca.
        None => "# password = \"...\"".to_string(),
    };
    let contents = format!(
        r#"# Configuración de Iskandar — generada por `iskandar init`
[server]
port = 8080
# Requerido para levantar el servidor: token que deben presentar los
# clientes en `Authorization: Bearer <token>`. Puedes darlo aquí o por la
# variable de entorno ISKANDAR_API_TOKEN (tiene prioridad sobre este valor).
# token = "reemplaza-esto-por-un-token-largo-y-aleatorio"

[providers.{provider}]
dll_path = '{dll}'
db_path = 'C:\Microsip datos\EMPRESA.FDB'
usuario = "{usuario}"
# Contraseña de la base: aquí o por la variable de entorno
# ISKANDAR_MICROSIP_PASSWORD (tiene prioridad y no la deja en disco).
{password}
existencias_negativas = true
validar_precio_minimo = false
"#
    );
    std::fs::write(path, contents)?;
    println!("Configuración creada en '{}'. Ajusta la ruta de la base de datos antes de usarla.", path.display());
    Ok(())
}

async fn serve(config_path: &Path, port: Option<u16>) -> Result<(), Box<dyn Error>> {
    let config = load_config(config_path)?;
    let registry = build_registry();
    let waivers = load_waivers(config_path)?;

    let mut providers = HashMap::new();
    for (name, provider_config) in &config.providers {
        match registry.create(name, provider_config) {
            Ok(provider) => {
                tracing::info!(provider = %name, "provider inicializado");

                // Gate hacia afuera: auditar al sistema al que este provider
                // se conecta ANTES de aceptar tráfico. Providers que no
                // implementan `SecurityAudit` (devuelven `None`) se saltan
                // el check — no es un error, simplemente no aplica.
                if let Some(security) = provider.security() {
                    match security.security_audit().await {
                        Ok(mut report) => {
                            aplicar_waivers(&mut report, &waivers);
                            if report.gate().is_clear() {
                                tracing::info!(provider = %name, "security audit: gate CLEAR");
                            } else {
                                eprintln!(
                                    "=== iskandar: el provider '{name}' tiene hallazgos de \
                                     seguridad BLOQUEANTES — el servidor no arrancará ===\n"
                                );
                                eprintln!("{}", formatear_reporte(&report));
                                return Err(format!(
                                    "provider '{name}': gate de seguridad BLOQUEADO — remedia \
                                     los hallazgos de arriba y vuelve a intentar (ver \
                                     `iskandar audit --provider {name}` para el detalle)"
                                )
                                .into());
                            }
                        }
                        Err(e) => {
                            return Err(format!(
                                "no se pudo auditar la seguridad del provider '{name}' \
                                 antes de arrancar: {e}"
                            )
                            .into());
                        }
                    }
                }

                providers.insert(name.clone(), provider);
            }
            Err(e) => {
                tracing::error!(provider = %name, error = %e, "no se pudo inicializar el provider");
            }
        }
    }
    if providers.is_empty() {
        tracing::warn!(
            "ningún provider activo — revisa las secciones [providers.*] de '{}'",
            config_path.display()
        );
    }

    let api_token = std::env::var("ISKANDAR_API_TOKEN")
        .ok()
        .or_else(|| config.server.token.clone())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            "no se configuró un token de autenticación para la API — define la variable de \
             entorno ISKANDAR_API_TOKEN o '[server].token' en la configuración antes de \
             levantar el servidor"
                .to_string()
        })?;

    let port = port.unwrap_or(config.server.port);
    let state = Arc::new(ApiState::new(providers, api_token));
    let app = iskandar_api::router(state);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("Iskandar escuchando en http://0.0.0.0:{port}");
    axum::serve(listener, app).await?;
    Ok(())
}
