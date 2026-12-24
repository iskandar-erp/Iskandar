//! Archivos de configuración del CLI: `iskandar.toml` y los waivers.

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use iskandar_core::{AuditReport, ProviderConfig, Waiver};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub providers: HashMap<String, ProviderConfig>,
}

#[derive(Debug, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "puerto_default")]
    pub port: u16,
    /// Token que deben presentar los clientes en `Authorization: Bearer
    /// <token>`. También puede darse por la variable de entorno
    /// `ISKANDAR_API_TOKEN` (tiene prioridad sobre este valor). El servidor
    /// se niega a arrancar si no hay token por ninguna de las dos vías.
    #[serde(default)]
    pub token: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: puerto_default(),
            token: None,
        }
    }
}

fn puerto_default() -> u16 {
    8080
}

/// Un waiver persistido: el dueño acepta el riesgo de un hallazgo
/// `Disposition::Informational` específico. Vive en `iskandar.waivers.toml`
/// (junto al archivo de config), NO en `iskandar.toml` — es estado de
/// decisión con timestamp, no configuración de despliegue; mezclarlo
/// invitaría a que un `iskandar init` o una edición de la config lo pisen.
#[derive(Debug, Clone, Deserialize)]
pub struct WaiverEntry {
    pub provider: String,
    pub finding_id: String,
    pub granted_at: String,
    pub note: String,
}

#[derive(Debug, Default, Deserialize)]
struct WaiversFile {
    #[serde(default, rename = "waiver")]
    waivers: Vec<WaiverEntry>,
}

fn waivers_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("iskandar.waivers.toml")
}

/// Carga `iskandar.waivers.toml` si existe; ausencia del archivo NO es
/// error (ningún waiver otorgado todavía es el estado normal).
pub fn load_waivers(config_path: &Path) -> Result<Vec<WaiverEntry>, Box<dyn Error>> {
    let path = waivers_path(config_path);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("no se pudo leer '{}': {e}", path.display()))?;
    let file: WaiversFile = toml::from_str(&raw)?;
    Ok(file.waivers)
}

/// Marca en el reporte los hallazgos que tienen un waiver vigente.
///
/// Un waiver que apunta a un hallazgo `Blocking` se ignora con una
/// advertencia en vez de aplicarse. La invariante real ("un Blocking nunca
/// se salta con firma") ya está garantizada por el tipo — `Finding::
/// is_blocking()`/`AuditReport::gate()` no consultan `waived` en absoluto,
/// así que un waiver aquí no podría des-bloquear nada aunque quisiéramos —
/// pero avisamos para que el operador no piense que su waiver tuvo efecto
/// en silencio.
pub fn aplicar_waivers(report: &mut AuditReport, waivers: &[WaiverEntry]) {
    for finding in &mut report.findings {
        let Some(w) = waivers
            .iter()
            .find(|w| w.provider == report.provider && w.finding_id == finding.id.0)
        else {
            continue;
        };
        if finding.is_blocking() {
            tracing::warn!(
                provider = %report.provider,
                finding = %finding.id.0,
                "hay un waiver para un hallazgo BLOQUEANTE — se ignora, un Blocking nunca se \
                 salta con firma"
            );
            continue;
        }
        finding.waived = Some(Waiver {
            granted_at: w.granted_at.clone(),
            note: w.note.clone(),
        });
    }
}

pub fn load_config(path: &Path) -> Result<AppConfig, Box<dyn Error>> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("no se pudo leer '{}': {e}", path.display()))?;
    Ok(toml::from_str(&raw)?)
}
