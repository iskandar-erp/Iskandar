//! CLI de Iskandar.
//!
//! ```text
//! iskandar init --provider microsip --dll-path "C:\Microsip\ApiMicrosip.dll"
//! iskandar serve --port 8080
//! iskandar test --provider microsip --json
//! iskandar tui --url http://127.0.0.1:8080
//! iskandar mcp --demo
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
//! - `mcp` usa stdout para el protocolo: ahí no va nada más.

mod cliente;
mod config;
mod demo;
mod mcp;
mod operaciones;
mod salida;
mod secretos;
mod tui;

use std::collections::HashMap;
use std::error::Error;
use std::io::IsTerminal;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use tracing_subscriber::EnvFilter;

use iskandar_api::ApiState;
use iskandar_core::{ERPProvider, ProviderRegistry};

use cliente::{ClienteApi, ENV_TOKEN};
use config::{aplicar_waivers, load_config, load_waivers};
use operaciones::{ConsultaEsquema, Esquema};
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

    /// Usa un Iskandar remoto (`iskandar serve`) en vez de la configuración
    /// local, p. ej. http://127.0.0.1:8080. Aplica a tui, mcp, test, audit
    /// y schema. El token se toma de ISKANDAR_API_TOKEN.
    #[arg(long, global = true, env = "ISKANDAR_URL")]
    url: Option<String>,

    /// Sin subcomando, en una terminal interactiva, abre la TUI.
    #[command(subcommand)]
    command: Option<Command>,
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
        /// Dirección donde escuchar. El valor por defecto solo admite este
        /// equipo y túneles SSH; 0.0.0.0 abre toda la red, sin cifrar.
        #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
        host: IpAddr,
        /// Lee los secretos de stdin: líneas CLAVE=valor con
        /// ISKANDAR_API_TOKEN o ISKANDAR_<PROVIDER>_PASSWORD, y una línea
        /// vacía al final. El servidor termina cuando stdin se cierra.
        #[arg(long)]
        secretos_stdin: bool,
    },
    /// Abre la interfaz de terminal (solo lectura).
    Tui {
        /// Provider que se muestra primero.
        #[arg(long)]
        provider: Option<String>,
        /// Vista inicial.
        #[arg(long, value_enum, default_value_t)]
        vista: tui::Vista,
        /// Usa datos de ejemplo, sin configuración ni ERP.
        #[arg(long, conflicts_with = "url")]
        demo: bool,
    },
    /// Servidor MCP para agentes de IA (solo lectura).
    ///
    /// Habla por stdin y stdout: lo arranca el agente, no una persona. En
    /// Claude Code: claude mcp add iskandar -- iskandar mcp --demo
    Mcp {
        /// Usa datos de ejemplo, sin configuración ni ERP.
        #[arg(long, conflicts_with = "url")]
        demo: bool,
        /// Incluye el identificador fiscal, el correo y el teléfono de los
        /// clientes. Se omiten porque lo que ve el agente llega al proveedor
        /// del modelo. Aun sin esto puede buscar por identificador fiscal, y
        /// así confirmar o deducir el de un cliente.
        #[arg(long)]
        datos_personales: bool,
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
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // clap sale con 2 ante argumentos inválidos, que aquí significa
            // "auditoría bloqueada". `--help` y `--version` siguen en 0.
            let _ = e.print();
            return if e.use_stderr() { SALIDA_ERROR.into() } else { ExitCode::SUCCESS };
        }
    };

    // stdout es solo para resultados: un log ahí invalidaría el `--json`. En
    // la TUI no hay logs: se dibujarían encima de la pantalla.
    if !matches!(cli.command, None | Some(Command::Tui { .. })) {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
            )
            .init();
    }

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
    let command = match cli.command {
        Some(c) => c,
        // Nunca abrir la TUI ante un script o un agente: se quedarían
        // esperando. Tampoco si no hay nada que mostrar.
        None if hay_terminal() && (cli.url.is_some() || config.exists()) => {
            Command::Tui { provider: None, vista: Default::default(), demo: false }
        }
        None => {
            Cli::command().print_help()?;
            return Ok(ExitCode::SUCCESS);
        }
    };
    let remoto = match (&cli.url, &command) {
        (_, Command::Init { .. } | Command::Serve { .. }) | (None, _) => None,
        (Some(url), _) => Some(conectar(url)?),
    };
    match command {
        Command::Init { provider, dll_path, usuario, password } => {
            init(config, &provider, dll_path.as_deref(), &usuario, password.as_deref())?;
        }
        Command::Serve { port, host, secretos_stdin } => {
            serve(config, host, port, secretos_stdin).await?
        },
        Command::Tui { provider, vista, demo } => {
            if !hay_terminal() {
                return Err("la TUI necesita una terminal interactiva; para scripts y agentes usa \
                            test, audit o schema con --json"
                    .into());
            }
            let (api, avisos) = match remoto {
                Some(api) => (api, Vec::new()),
                None => api_local(config, demo)?,
            };
            tui::ejecutar(api, provider, vista, avisos).await?;
            // Sin esto, el runtime esperaría a que termine cualquier consulta
            // en curso (hasta un minuto) antes de devolver la terminal.
            std::process::exit(0);
        }
        Command::Mcp {
            demo,
            datos_personales,
        } => {
            let (api, avisos) = match remoto {
                Some(api) => (api, Vec::new()),
                None => api_local(config, demo)?,
            };
            for aviso in &avisos {
                tracing::warn!("{aviso}");
            }
            if std::io::stdin().is_terminal() {
                eprintln!(
                    "aviso: esto espera a un agente por stdin, no a una persona (Ctrl+C para \
                     salir). Ver \"Agentes de IA\" en el README."
                );
            }
            mcp::ejecutar(api, avisos, datos_personales).await?;
            // Igual que en la TUI: no esperar a una consulta en curso.
            std::process::exit(0);
        }
        Command::Test { provider, json } => {
            let estado = match &remoto {
                Some(api) => api.conexion(&provider).await?,
                None => operaciones::probar(&build_registry(), config, &provider).await?,
            };
            imprimir(&estado, json, formatear_conexion)?;
            if !estado.conexion.ok {
                return Ok(SALIDA_ERROR.into());
            }
        }
        Command::Audit { provider, json } => {
            let reporte = match &remoto {
                Some(api) => api.auditoria(&provider).await?,
                None => operaciones::auditar(&build_registry(), config, &provider).await?,
            };
            imprimir(&reporte, json, formatear_reporte)?;
            if !reporte.gate().is_clear() {
                return Ok(SALIDA_BLOQUEADO.into());
            }
        }
        Command::Schema { provider, tabla, valores, muestra, json } => {
            let consulta = ConsultaEsquema::new(tabla, valores, muestra);
            let esquema = match &remoto {
                Some(api) => esquema_remoto(api, &provider, consulta).await?,
                None => {
                    operaciones::esquema(&build_registry(), config, &provider, consulta).await?
                }
            };
            imprimir(&esquema, json, formatear_esquema)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn hay_terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn conectar(url: &str) -> Result<ClienteApi, Box<dyn Error>> {
    let token = std::env::var(ENV_TOKEN)
        .ok()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| format!("para usar --url define {ENV_TOKEN} con el token del servidor"))?;
    let api = ClienteApi::http(url, token)?;
    if api.sin_cifrar() {
        eprintln!(
            "aviso: la conexión con {} no va cifrada: el token y los datos son visibles en la red",
            api.origen()
        );
    }
    Ok(api)
}

/// API dentro del proceso con los providers de la configuración. Los que no
/// se pueden crear se devuelven como avisos, para mostrarlos en la TUI.
fn api_local(config_path: &Path, demo: bool) -> Result<(ClienteApi, Vec<String>), Box<dyn Error>> {
    let mut avisos = Vec::new();
    let mut providers: HashMap<String, Arc<dyn ERPProvider>> = HashMap::new();
    let mut waivers = Vec::new();
    if demo {
        providers.insert("demo".into(), Arc::new(demo::Demo));
    } else {
        let registry = build_registry();
        waivers = load_waivers(config_path)?;
        for (name, provider_config) in &load_config(config_path)?.providers {
            match registry.create(name, provider_config) {
                Ok(p) => {
                    providers.insert(name.clone(), p);
                }
                Err(e) => avisos.push(format!("{name}: {}", operaciones::explicar(e, name))),
            }
        }
        if providers.is_empty() {
            return Err(match avisos.is_empty() {
                true => format!("no hay providers en '{}'", config_path.display()),
                false => avisos.join("; "),
            }
            .into());
        }
    }
    // El router vive en este proceso y no abre puertos: el token solo tiene
    // que coincidir en ambos lados.
    let token = "en-proceso".to_string();
    let state = ApiState::new(providers, token.clone())
        .con_ajuste_de_reporte(move |r| aplicar_waivers(r, &waivers));
    Ok((ClienteApi::en_proceso(iskandar_api::router(Arc::new(state)), token), avisos))
}

async fn esquema_remoto(
    api: &ClienteApi,
    provider: &str,
    consulta: ConsultaEsquema,
) -> Result<Esquema, Box<dyn Error>> {
    match consulta {
        ConsultaEsquema::Tablas => Ok(Esquema::Tablas { tablas: api.tablas(provider).await? }),
        ConsultaEsquema::Columnas { tabla } => Ok(Esquema::Columnas {
            columnas: api.columnas(provider, &tabla).await?,
            tabla: tabla.to_uppercase(),
        }),
        ConsultaEsquema::Valores { .. } | ConsultaEsquema::Muestra { .. } => {
            Err("--valores y --muestra leen datos de cualquier tabla: solo funcionan en el equipo \
                 donde corre el ERP, no con --url"
                .into())
        }
    }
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
    let mut registry = ProviderRegistry::new();
    #[cfg(windows)]
    registry.register(
        "microsip",
        Box::new(iskandar_microsip::MicrosipProvider::from_provider_config),
    );
    registry.register("demo", Box::new(|_| Ok(Arc::new(demo::Demo))));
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

async fn serve(
    config_path: &Path,
    host: IpAddr,
    port: Option<u16>,
    secretos_stdin: bool,
) -> Result<(), Box<dyn Error>> {
    let mut config = load_config(config_path)?;
    if secretos_stdin {
        if std::io::stdin().is_terminal() {
            return Err("--secretos-stdin no acepta una terminal: los secretos se verían en \
                        pantalla"
                .into());
        }
        let pares = secretos::leer(std::io::stdin().lock())?;
        secretos::aplicar(pares, &mut config, |v| {
            std::env::var_os(v).is_some_and(|valor| !valor.is_empty())
        })?;
    }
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
    let state = ApiState::new(providers, api_token)
        .con_ajuste_de_reporte(move |r| aplicar_waivers(r, &waivers));
    let state = Arc::new(state);
    let app = iskandar_api::router(state);

    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    tracing::info!("Iskandar escuchando en http://{}", listener.local_addr()?);
    if !host.is_loopback() {
        tracing::warn!("accesible desde la red SIN cifrar: el token y los datos son visibles en ella");
    }
    let servidor = axum::serve(listener, app);
    if secretos_stdin {
        servidor.with_graceful_shutdown(cierre_de_stdin()).await?;
    } else {
        servidor.await?;
    }
    Ok(())
}

/// Termina cuando stdin se cierra, es decir, cuando desaparece quien arrancó
/// el servidor: así no queda huérfano al cortarse una sesión SSH.
async fn cierre_de_stdin() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Un hilo propio: el runtime esperaría a una lectura bloqueada al salir.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = tx.send(());
    });
    let _ = rx.await;
    tracing::info!("stdin se cerró: el servidor termina");
}
