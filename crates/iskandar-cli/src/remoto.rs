//! `iskandar remoto <nombre>`: la TUI contra otro equipo, por SSH.
//!
//! Pide aquí la contraseña de la base, arranca allá `serve --secretos-stdin`
//! con un token que solo vale para esta sesión y abre la TUI por un túnel.
//! En el otro equipo no queda nada: el servidor termina al cerrarse la
//! conexión, también si se corta.
//!
//! La conexión la hace el programa `ssh` del sistema, así que valen las
//! llaves, el agente y `~/.ssh/config` de siempre.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal;
use serde::Deserialize;

use crate::cliente::{ClienteApi, ENV_TOKEN};

/// Cuánto se espera a que el servidor termine solo antes de cortar `ssh`.
const ESPERA_CIERRE: Duration = Duration::from_secs(5);

const EJEMPLO: &str = r#"[win]
host = "192.168.1.65"
usuario = "usuario de Windows"
ejecutable = 'C:\Iskandar\iskandar.exe'
config = 'C:\Iskandar\iskandar.toml'"#;

/// Un equipo de `remotos.toml`. No lleva secretos.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remoto {
    /// Nombre, IP o alias de `~/.ssh/config`.
    host: String,
    usuario: Option<String>,
    /// Rutas en el otro equipo.
    ejecutable: String,
    config: String,
    #[serde(default = "provider_default")]
    provider: String,
}

fn provider_default() -> String {
    "microsip".into()
}

/// `$XDG_CONFIG_HOME/iskandar/remotos.toml`, o `~/.config/...` sin ella.
fn ruta() -> Result<PathBuf, String> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .map(|d| d.join("iskandar").join("remotos.toml"))
        .ok_or_else(|| "no se encontró tu carpeta de usuario".into())
}

pub fn cargar(nombre: &str) -> Result<Remoto, String> {
    let ruta = ruta()?;
    let texto = match std::fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "falta '{}'. Créalo con los datos del otro equipo, sin contraseñas:\n\n{EJEMPLO}",
                ruta.display()
            ))
        }
        Err(e) => return Err(format!("no se pudo leer '{}': {e}", ruta.display())),
    };
    elegir(&texto, nombre, &ruta)
}

fn elegir(texto: &str, nombre: &str, ruta: &Path) -> Result<Remoto, String> {
    let mut remotos: BTreeMap<String, Remoto> =
        toml::from_str(texto).map_err(|e| format!("'{}' no es válido: {e}", ruta.display()))?;
    let Some(remoto) = remotos.remove(nombre) else {
        let hay: Vec<_> = remotos.into_keys().collect();
        return Err(format!(
            "no hay un equipo '{nombre}' en '{}'. Equipos: {}",
            ruta.display(),
            if hay.is_empty() { "ninguno".into() } else { hay.join(", ") }
        ));
    };
    // ssh lo tomaría por una opción.
    if remoto.host.is_empty() || remoto.host.starts_with('-') {
        return Err(format!("el host de '{nombre}' no es válido"));
    }
    if [&remoto.ejecutable, &remoto.config].iter().any(|r| r.contains(['"', '\r', '\n'])) {
        return Err(format!("las rutas de '{nombre}' no pueden llevar comillas dobles"));
    }
    Ok(remoto)
}

impl Remoto {
    fn argumentos(&self, puerto_local: u16, puerto_remoto: u16) -> Vec<String> {
        // Solo con espacios: PowerShell no ejecuta una ruta entre comillas.
        let citar = |r: &str| match r.contains(' ') {
            true => format!("\"{r}\""),
            false => r.to_string(),
        };
        let mut args: Vec<String> = vec!["-T".into()];
        for opcion in [
            // Sin el túnel no hay nada que mostrar.
            "ExitOnForwardFailure=yes",
            // Una conexión compartida seguiría abierta al salir.
            "ControlMaster=no",
            "ControlPath=none",
            "ConnectTimeout=15",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
        ] {
            args.extend(["-o".into(), opcion.into()]);
        }
        args.extend(["-L".into(), format!("127.0.0.1:{puerto_local}:127.0.0.1:{puerto_remoto}")]);
        if let Some(usuario) = &self.usuario {
            args.extend(["-l".into(), usuario.clone()]);
        }
        args.extend(["--".into(), self.host.clone()]);
        args.push(format!(
            "{} --config {} serve --host 127.0.0.1 --port {puerto_remoto} --secretos-stdin",
            citar(&self.ejecutable),
            citar(&self.config)
        ));
        args
    }

    /// Pide la contraseña, arranca el servidor y espera a que esté listo.
    /// Los avisos son los problemas que el servidor registró al arrancar.
    pub fn conectar(&self, nombre: &str) -> Result<(Sesion, ClienteApi, Vec<String>), String> {
        let password = pedir_secreto(&format!("Contraseña de {} en {nombre}: ", self.provider))?;
        let azar = |b: &mut [u8]| {
            getrandom::fill(b).map_err(|e| format!("no se pudo generar el token: {e}"))
        };
        let mut token = [0u8; 32];
        azar(&mut token)?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        // Del rango dinámico; si está ocupado, el servidor lo dice y termina.
        let mut p = [0u8; 2];
        azar(&mut p)?;
        let puerto_remoto = 49152 + u16::from_le_bytes(p) % 16384;
        let puerto_local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|l| l.local_addr())
            .map_err(|e| format!("no hay un puerto libre: {e}"))?
            .port();

        eprintln!("Conectando con {nombre}…");
        let mut ssh = Command::new("ssh");
        ssh.args(self.argumentos(puerto_local, puerto_remoto));
        let secretos = format!(
            "{ENV_TOKEN}={token}\nISKANDAR_{}_PASSWORD={password}\n\n",
            self.provider.to_uppercase()
        );
        let (sesion, mut avisos) = Sesion::abrir(ssh, &secretos)?;
        // Lo demás es de ssh, como el mensaje de bienvenida del equipo.
        avisos.retain(|a| a.contains(" WARN ") || a.contains("ERROR "));
        let api = ClienteApi::http(&format!("http://127.0.0.1:{puerto_local}"), token)?;
        Ok((sesion, api, avisos))
    }
}

/// El `ssh` en marcha. Al soltarla se cierra su entrada, que es la señal
/// para que el servidor termine.
pub struct Sesion(Child);

impl Sesion {
    fn abrir(mut programa: Command, secretos: &str) -> Result<(Self, Vec<String>), String> {
        let hijo = programa
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("no se pudo ejecutar ssh: {e}"))?;
        let mut sesion = Sesion(hijo);
        if let Some(entrada) = sesion.0.stdin.as_mut() {
            // Si falla es que ssh ya terminó: su salida dice por qué.
            let _ = entrada.write_all(secretos.as_bytes()).and_then(|()| entrada.flush());
        }
        let Some(salida) = sesion.0.stderr.take() else {
            return Err("no se pudo leer la salida de ssh".into());
        };
        let mut salida = BufReader::new(salida);
        let mut avisos = Vec::new();
        loop {
            let mut linea = Vec::new();
            if !matches!(salida.read_until(b'\n', &mut linea), Ok(n) if n > 0) {
                return Err(match avisos.is_empty() {
                    true => "la conexión se cerró antes de que el servidor arrancara".into(),
                    false => avisos.join("\n"),
                });
            }
            let linea = limpiar(&String::from_utf8_lossy(&linea));
            if linea.contains("escuchando en http://") {
                break;
            }
            // Los INFO del servidor y el aviso de ssh sobre el cifrado
            // poscuántico no piden hacer nada.
            if !linea.is_empty() && !linea.contains(" INFO ") && !linea.starts_with("** ") {
                avisos.push(linea);
            }
        }
        // Si nadie leyera, el servidor se detendría al llenarse el pipe.
        std::thread::spawn(move || std::io::copy(&mut salida, &mut std::io::sink()));
        Ok((sesion, avisos))
    }
}

impl Drop for Sesion {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let limite = Instant::now() + ESPERA_CIERRE;
        while Instant::now() < limite {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Quita colores y caracteres de control: el texto viene de otro equipo.
fn limpiar(linea: &str) -> String {
    let mut limpia = String::new();
    let mut letras = linea.chars().peekable();
    while let Some(c) = letras.next() {
        if c == '\u{1b}' && letras.next_if_eq(&'[').is_some() {
            while letras.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
        } else if !c.is_control() {
            limpia.push(c);
        }
    }
    limpia.trim_end().to_string()
}

/// Lee una línea de la terminal sin mostrarla.
fn pedir_secreto(etiqueta: &str) -> Result<String, String> {
    struct ModoCrudo;
    impl Drop for ModoCrudo {
        fn drop(&mut self) {
            let _ = terminal::disable_raw_mode();
            eprintln!();
        }
    }

    eprint!("{etiqueta}");
    terminal::enable_raw_mode().map_err(|e| format!("no se pudo leer la terminal: {e}"))?;
    let _modo = ModoCrudo;
    let mut secreto = String::new();
    loop {
        let evento = event::read().map_err(|e| format!("no se pudo leer la terminal: {e}"))?;
        let Event::Key(tecla) = evento else { continue };
        if tecla.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = tecla.modifiers.contains(KeyModifiers::CONTROL);
        match tecla.code {
            KeyCode::Enter if secreto.is_empty() => return Err("no se dio la contraseña".into()),
            KeyCode::Enter => return Ok(secreto),
            KeyCode::Esc => return Err("cancelado".into()),
            KeyCode::Char('c') if ctrl => return Err("cancelado".into()),
            KeyCode::Char('u') if ctrl => secreto.clear(),
            KeyCode::Backspace => {
                secreto.pop();
            }
            // AltGr llega como Ctrl+Alt en Windows.
            KeyCode::Char(c) if !ctrl || tecla.modifiers.contains(KeyModifiers::ALT) => {
                secreto.push(c)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(extra: &str) -> Result<Remoto, String> {
        let texto = format!("{EJEMPLO}\n{extra}");
        elegir(&texto, "win", Path::new("remotos.toml"))
    }

    #[test]
    fn el_ejemplo_es_valido_y_los_errores_orientan() {
        assert_eq!(win("").unwrap().provider, "microsip");
        let e = elegir(EJEMPLO, "otro", Path::new("r.toml")).unwrap_err();
        assert!(e.contains("otro") && e.contains("Equipos: win"), "{e}");
        // Un secreto en el archivo no debe pasar inadvertido.
        assert!(win("password = \"x\"").is_err());
        let opcion = EJEMPLO.replace("192.168.1.65", "-oProxyCommand=x");
        assert!(elegir(&opcion, "win", Path::new("r.toml")).is_err());
    }

    #[test]
    fn el_comando_no_lleva_secretos_y_solo_escucha_en_el_equipo() {
        let mut r = win("").unwrap();
        r.config = r"D:\Mis datos\iskandar.toml".into();
        let args = r.argumentos(5000, 6000);
        assert!(args.contains(&"127.0.0.1:5000:127.0.0.1:6000".to_string()));
        let fin = &args[args.len() - 5..];
        assert_eq!(fin[..4], ["-l", "usuario de Windows", "--", "192.168.1.65"]);
        assert_eq!(
            fin[4],
            r#"C:\Iskandar\iskandar.exe --config "D:\Mis datos\iskandar.toml" serve --host 127.0.0.1 --port 6000 --secretos-stdin"#
        );
    }

    #[test]
    fn limpia_colores_y_controles() {
        assert_eq!(limpiar("\u{1b}[2m2026\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m ñ\u{7}\r\n"), "2026  INFO ñ");
    }

    #[cfg(unix)]
    fn sh(guion: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", guion]);
        c
    }

    #[cfg(unix)]
    #[test]
    fn la_sesion_entrega_los_secretos_y_termina_al_soltarla() {
        let archivo = std::env::temp_dir().join(format!("iskandar-remoto-{}", std::process::id()));
        let guion = format!(
            "read a; echo '** aviso de ssh' >&2; echo 'x  INFO y' >&2; echo 'x  WARN cuidado' >&2; \
             echo 'x  INFO escuchando en http://127.0.0.1:1' >&2; cat >/dev/null; echo \"$a\" >'{}'",
            archivo.display()
        );
        let (sesion, avisos) = Sesion::abrir(sh(&guion), "A=b\n\n").unwrap();
        assert_eq!(avisos, ["x  WARN cuidado"]);
        assert!(!archivo.exists());
        drop(sesion);
        assert_eq!(std::fs::read_to_string(&archivo).unwrap(), "A=b\n");
        std::fs::remove_file(&archivo).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn si_no_arranca_dice_por_que() {
        let e = Sesion::abrir(sh("echo 'Permission denied' >&2; exit 255"), "A=b\n\n").err();
        assert_eq!(e.unwrap(), "Permission denied");
    }
}
