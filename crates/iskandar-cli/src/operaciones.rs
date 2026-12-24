//! Lógica de los subcomandos, sin imprimir nada: cada operación devuelve
//! datos y quien la llama decide cómo presentarlos (texto, JSON, TUI).

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use iskandar_core::{
    AuditReport, Columna, ERPClient, ERPProvider, EstadoConexion, IskandarError, ProviderConfig,
    ProviderRegistry,
};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::config::{aplicar_waivers, load_config, load_waivers};

pub async fn probar(
    registry: &ProviderRegistry,
    config_path: &Path,
    provider_name: &str,
) -> Result<EstadoConexion, Box<dyn Error>> {
    let provider = crear(registry, config_path, provider_name)?;
    Ok(EstadoConexion::probar(provider.as_ref()).await)
}

/// Corre el gate hacia afuera bajo demanda (fuera del boot de `serve`), con
/// los waivers ya aplicados al reporte.
pub async fn auditar(
    registry: &ProviderRegistry,
    config_path: &Path,
    provider_name: &str,
) -> Result<AuditReport, Box<dyn Error>> {
    let provider = crear(registry, config_path, provider_name)?;
    let security = provider.security().ok_or_else(|| {
        format!(
            "el provider '{provider_name}' no implementa auditoría de seguridad \
             (SecurityAudit) — no hay nada que auditar"
        )
    })?;

    let mut report = security.security_audit().await?;
    aplicar_waivers(&mut report, &load_waivers(config_path)?);
    Ok(report)
}

/// Qué parte del esquema se pide, según los flags de `iskandar schema`.
#[derive(Debug, PartialEq, Eq)]
pub enum ConsultaEsquema {
    Tablas,
    Columnas { tabla: String },
    Valores { tabla: String, campo: String },
    Muestra { tabla: String, limite: u32 },
}

impl ConsultaEsquema {
    pub fn new(tabla: Option<String>, valores: Option<String>, muestra: Option<u32>) -> Self {
        match (tabla, valores, muestra) {
            (None, _, _) => Self::Tablas,
            (Some(tabla), Some(campo), _) => Self::Valores { tabla, campo },
            (Some(tabla), None, Some(limite)) => Self::Muestra { tabla, limite },
            (Some(tabla), None, None) => Self::Columnas { tabla },
        }
    }
}

/// Resultado de `iskandar schema`. En JSON, la clave presente (`tablas`,
/// `columnas`, `valores` o `filas`) indica de qué consulta se trata.
#[derive(Debug, Serialize)]
#[serde(untagged)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Esquema {
    Tablas { tablas: Vec<String> },
    Columnas { tabla: String, columnas: Vec<Columna> },
    Valores { tabla: String, campo: String, valores: Vec<String> },
    Muestra { tabla: String, filas: Vec<Fila> },
}

/// Fila de muestra: pares campo/valor en el orden de la tabla. En JSON es
/// un objeto con todos los valores como texto, tal como los da el ERP.
#[derive(Debug)]
pub struct Fila(pub Vec<(String, String)>);

impl Serialize for Fila {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (campo, valor) in &self.0 {
            map.serialize_entry(campo, valor)?;
        }
        map.end()
    }
}

pub async fn esquema(
    registry: &ProviderRegistry,
    config_path: &Path,
    provider_name: &str,
    consulta: ConsultaEsquema,
) -> Result<Esquema, Box<dyn Error>> {
    match consulta {
        ConsultaEsquema::Tablas => {
            let client = ERPClient::new(crear(registry, config_path, provider_name)?);
            Ok(Esquema::Tablas { tablas: client.esquema()?.tablas().await? })
        }
        ConsultaEsquema::Columnas { tabla } => {
            let client = ERPClient::new(crear(registry, config_path, provider_name)?);
            Ok(Esquema::Columnas {
                columnas: client.esquema()?.columnas(&tabla).await?,
                tabla: tabla.to_uppercase(),
            })
        }
        ConsultaEsquema::Valores { .. } | ConsultaEsquema::Muestra { .. } => {
            datos_microsip(config_path, provider_name, consulta).await
        }
    }
}

/// `--valores` y `--muestra` leen datos, no metadatos: son diagnóstico local
/// de Microsip y por eso no forman parte de `EsquemaModule` ni de la API.
#[cfg(not(windows))]
async fn datos_microsip(
    _config_path: &Path,
    _provider_name: &str,
    _consulta: ConsultaEsquema,
) -> Result<Esquema, Box<dyn Error>> {
    Err("--valores y --muestra solo están disponibles en Windows (requieren ApiMicrosip.dll)".into())
}

#[cfg(windows)]
async fn datos_microsip(
    config_path: &Path,
    provider_name: &str,
    consulta: ConsultaEsquema,
) -> Result<Esquema, Box<dyn Error>> {
    let provider_config = config_de(config_path, provider_name)?;
    if provider_name != "microsip" {
        return Err(format!(
            "--valores y --muestra solo soportan el provider 'microsip' (recibido: \
             '{provider_name}')"
        )
        .into());
    }
    let microsip_config = provider_config.typed::<iskandar_microsip::MicrosipConfig>()?;
    let provider = iskandar_microsip::MicrosipProvider::new(microsip_config)?;

    match consulta {
        ConsultaEsquema::Valores { tabla, campo } => Ok(Esquema::Valores {
            valores: provider.valores_distintos(&tabla, &campo).await?,
            tabla: tabla.to_uppercase(),
            campo: campo.to_uppercase(),
        }),
        ConsultaEsquema::Muestra { tabla, limite } => {
            let filas = provider.muestra_tabla(&tabla, limite).await?;
            if filas.is_empty() {
                // Falla si la tabla no existe; si solo está vacía, sigue.
                iskandar_core::EsquemaModule::columnas(&provider, &tabla).await?;
            }
            Ok(Esquema::Muestra {
                filas: filas.into_iter().map(Fila).collect(),
                tabla: tabla.to_uppercase(),
            })
        }
        ConsultaEsquema::Tablas | ConsultaEsquema::Columnas { .. } => {
            unreachable!("las resuelve `esquema` con EsquemaModule")
        }
    }
}

fn crear(
    registry: &ProviderRegistry,
    config_path: &Path,
    provider_name: &str,
) -> Result<Arc<dyn ERPProvider>, Box<dyn Error>> {
    let config = config_de(config_path, provider_name)?;
    registry.create(provider_name, &config).map_err(|e| explicar(e, provider_name))
}

/// Microsip fuera de Windows no está "sin registrar" por un error del
/// usuario: hay que decirle cómo sí puede usarlo.
pub fn explicar(e: IskandarError, provider_name: &str) -> Box<dyn Error> {
    match e {
        IskandarError::UnknownProvider(_) if provider_name == "microsip" && !cfg!(windows) => {
            "el provider 'microsip' solo corre en Windows: conéctate con --url a un Iskandar que \
             esté corriendo allá (`iskandar serve`)"
                .into()
        }
        e => e.into(),
    }
}

/// Sección `[providers.<nombre>]` del archivo de configuración.
fn config_de(config_path: &Path, provider_name: &str) -> Result<ProviderConfig, Box<dyn Error>> {
    load_config(config_path)?.providers.remove(provider_name).ok_or_else(|| {
        format!(
            "no hay sección [providers.{provider_name}] en '{}'",
            config_path.display()
        )
        .into()
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use async_trait::async_trait;
    use iskandar_core::models::Pais;
    use iskandar_core::{
        AuditError, Disposition, Finding, FindingId, Remediation,
        Reverify, SecurityAudit, Severity,
    };
    use serde_json::json;

    use super::*;
    use crate::salida::{formatear_conexion, formatear_esquema};

    struct Falso {
        conecta: bool,
        disposicion: Disposition,
    }

    #[async_trait]
    impl ERPProvider for Falso {
        fn name(&self) -> &'static str {
            "falso"
        }
        fn version(&self) -> String {
            "1.0".into()
        }
        fn paises(&self) -> &[Pais] {
            &[]
        }
        async fn probar_conexion(&self) -> iskandar_core::Result<()> {
            if self.conecta {
                Ok(())
            } else {
                Err(IskandarError::Validation("sin red".into()))
            }
        }
        fn security(&self) -> Option<&dyn SecurityAudit> {
            Some(self)
        }
    }

    #[async_trait]
    impl SecurityAudit for Falso {
        async fn security_audit(&self) -> Result<AuditReport, AuditError> {
            Ok(AuditReport {
                provider: "falso".into(),
                findings: vec![Finding {
                    id: FindingId::new("falso.hallazgo"),
                    title: "t".into(),
                    detail: "d".into(),
                    severity: Severity::High,
                    disposition: self.disposicion,
                    remediation: Remediation {
                        summary: "r".into(),
                        steps: vec![],
                        reverify: Reverify::ReRunCheck,
                    },
                    evidence: None,
                    waived: None,
                }],
            })
        }
    }

    fn registry(conecta: bool, disposicion: Disposition) -> ProviderRegistry {
        let mut r = ProviderRegistry::new();
        r.register("falso", Box::new(move |_| Ok(Arc::new(Falso { conecta, disposicion }))));
        r
    }

    /// Carpeta temporal propia de cada test, con config y waiver de `falso`.
    fn config(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("iskandar-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("iskandar.waivers.toml"),
            "[[waiver]]\nprovider = 'falso'\nfinding_id = 'falso.hallazgo'\n\
             granted_at = '2026-01-01'\nnote = 'ok'\n",
        )
        .unwrap();
        let path = dir.join("iskandar.toml");
        std::fs::write(&path, "[providers.falso]\n").unwrap();
        path
    }

    #[tokio::test]
    async fn conexion_fallida_es_un_resultado() {
        let path = config("conexion");
        let estado =
            probar(&registry(false, Disposition::Informational), &path, "falso").await.unwrap();
        let v = serde_json::to_value(&estado).unwrap();
        assert_eq!(v["provider"], "falso");
        assert_eq!(v["conexion"]["ok"], false);
        assert!(v["conexion"]["error"].as_str().unwrap().contains("sin red"));
        assert!(formatear_conexion(&estado).contains("FALLÓ"));

        let estado =
            probar(&registry(true, Disposition::Informational), &path, "falso").await.unwrap();
        assert_eq!(
            serde_json::to_value(&estado.conexion).unwrap(),
            json!({"ok": true, "error": null})
        );
    }

    #[tokio::test]
    async fn provider_sin_seccion_es_error() {
        let path = config("sin-seccion");
        let e = probar(&registry(true, Disposition::Informational), &path, "otro")
            .await
            .unwrap_err();
        assert!(e.to_string().contains("[providers.otro]"));
    }

    #[tokio::test]
    async fn waiver_se_aplica_solo_a_informativos() {
        let path = config("waivers");
        let r = auditar(&registry(true, Disposition::Informational), &path, "falso").await.unwrap();
        assert!(r.findings[0].waived.is_some());
        assert!(r.gate().is_clear());

        let r = auditar(&registry(true, Disposition::Blocking), &path, "falso").await.unwrap();
        assert!(r.findings[0].waived.is_none());
        assert!(!r.gate().is_clear());
    }

    #[test]
    fn json_es_ascii_y_conserva_el_contenido() {
        let original = json!({"nombre": "José Ñuño 😀", "ruta": "C:\\x"});
        let texto = crate::salida::json_ascii(&original).unwrap();
        assert!(texto.is_ascii());
        assert!(texto.contains("Jos\\u00e9"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&texto).unwrap(), original);
    }

    #[test]
    fn consulta_segun_flags() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(ConsultaEsquema::new(None, None, None), ConsultaEsquema::Tablas);
        assert_eq!(
            ConsultaEsquema::new(s("T"), None, None),
            ConsultaEsquema::Columnas { tabla: "T".into() }
        );
        assert_eq!(
            ConsultaEsquema::new(s("T"), s("C"), Some(3)),
            ConsultaEsquema::Valores { tabla: "T".into(), campo: "C".into() }
        );
        assert_eq!(
            ConsultaEsquema::new(s("T"), None, Some(3)),
            ConsultaEsquema::Muestra { tabla: "T".into(), limite: 3 }
        );
    }

    #[test]
    fn muestra_conserva_el_orden_de_columnas() {
        let esquema = Esquema::Muestra {
            tabla: "T".into(),
            filas: vec![Fila(vec![("Z".into(), "1".into()), ("A".into(), "2".into())])],
        };
        assert_eq!(
            serde_json::to_string(&esquema).unwrap(),
            r#"{"tabla":"T","filas":[{"Z":"1","A":"2"}]}"#
        );
        assert!(formatear_esquema(&esquema).starts_with("1 fila(s) de muestra de T:"));
    }

    #[test]
    fn columnas_en_json() {
        let esquema = Esquema::Columnas {
            tabla: "T".into(),
            columnas: vec![Columna { nombre: "ID".into(), tipo: "INTEGER".into() }],
        };
        assert_eq!(
            serde_json::to_value(&esquema).unwrap(),
            json!({"tabla": "T", "columnas": [{"nombre": "ID", "tipo": "INTEGER"}]})
        );
    }
}
