//! Configuración y tipos propios del provider Microsip.

use std::env::VarError;

use iskandar_core::{IskandarError, Result};
use serde::{Deserialize, Serialize};

/// Variable de entorno con la contraseña de la base. Tiene prioridad sobre
/// `password` en el TOML y evita dejarla escrita en disco.
pub const ENV_PASSWORD: &str = "ISKANDAR_MICROSIP_PASSWORD";

/// Sección `[providers.microsip]` del TOML del usuario.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicrosipConfig {
    /// Ruta a `ApiMicrosip.dll`.
    pub dll_path: String,
    /// Base de empresa Firebird, local (`C:\...\SF.FDB`) o remota
    /// (`host:C:\...\SF.FDB`).
    pub db_path: String,
    pub usuario: String,
    /// Opcional en el TOML si se define [`ENV_PASSWORD`]. Es un secreto:
    /// no registrar esta config completa en logs (deriva `Debug`).
    #[serde(default)]
    pub password: String,
    /// Base de Metadatos, necesaria para `ChecaCompatibilidad*`.
    pub metadatos_path: Option<String>,
    /// Regla de negocio: permitir existencias negativas
    /// (`SetReglasVentas` / `SetReglasInventarios`).
    #[serde(default)]
    pub existencias_negativas: bool,
    /// Regla de negocio: validar precio mínimo en ventas.
    #[serde(default)]
    pub validar_precio_minimo: bool,
}

impl MicrosipConfig {
    /// Fija la contraseña definitiva: la de [`ENV_PASSWORD`] si está
    /// definida y no vacía; si no, la del TOML.
    pub fn aplicar_password_de_entorno(&mut self) -> Result<()> {
        let entorno = match std::env::var(ENV_PASSWORD) {
            Ok(v) => Some(v),
            Err(VarError::NotPresent) => None,
            // Sin incluir el valor: es la contraseña.
            Err(VarError::NotUnicode(_)) => {
                return Err(IskandarError::Config(format!(
                    "la variable de entorno {ENV_PASSWORD} no es Unicode válido"
                )))
            }
        };
        self.password = resolver_password(entorno, &self.password)?;
        Ok(())
    }
}

/// Separada de la lectura del entorno para probarla sin modificarlo.
fn resolver_password(entorno: Option<String>, toml: &str) -> Result<String> {
    entorno
        .filter(|p| !p.is_empty())
        .or_else(|| (!toml.is_empty()).then(|| toml.to_string()))
        .ok_or_else(|| {
            IskandarError::Config(format!(
                "falta la contraseña de la base: define la variable de entorno {ENV_PASSWORD} \
                 o 'password' en [providers.microsip]"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_entorno_gana_sobre_el_toml() {
        assert_eq!(resolver_password(Some("env".into()), "toml").unwrap(), "env");
        assert_eq!(resolver_password(Some("env".into()), "").unwrap(), "env");
    }

    #[test]
    fn sin_entorno_o_vacio_usa_el_toml() {
        assert_eq!(resolver_password(None, "toml").unwrap(), "toml");
        assert_eq!(resolver_password(Some(String::new()), "toml").unwrap(), "toml");
    }

    #[test]
    fn sin_ninguna_fuente_es_error() {
        let e = resolver_password(None, "").unwrap_err();
        assert!(e.to_string().contains(ENV_PASSWORD));
    }

    #[test]
    fn password_es_opcional_en_la_config() {
        let config: MicrosipConfig = serde_json::from_value(serde_json::json!({
            "dll_path": "a.dll", "db_path": "b.fdb", "usuario": "u"
        }))
        .unwrap();
        assert!(config.password.is_empty());
    }
}
