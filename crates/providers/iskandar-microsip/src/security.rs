//! Implementación de `SecurityAudit` para Microsip.
//!
//! v1: dos hallazgos, ambos reusando `MicrosipDll::connect()`/`disconnect()`
//! ya validados en vivo (`dll.rs`) — sin FFI nueva.
//!
//! - `F-MSIP-FACTORY-CREDS-ACTIVE`: probe activo. Intenta conectar al
//!   Firebird REAL configurado (`config.db_path`) con la credencial de
//!   fábrica `SYSDBA`/`masterkey`, sin importar qué credencial tenga
//!   configurada Iskandar. Si conecta, el Firebird de destino sigue
//!   aceptando la contraseña de fábrica — `Critical` + `Blocking`.
//! - `F-MSIP-FACTORY-CREDS-CONFIG`: chequeo estático, señal débil
//!   complementaria. Si la config LOCAL de Iskandar también usa
//!   `SYSDBA`/`masterkey`, se informa (no bloquea) — es una pista, no una
//!   prueba: con Legacy_Auth, Firebird solo usa los primeros 8 caracteres
//!   de la contraseña, así que comparar el string completo es débil por diseño;
//!   la señal fuerte es el probe activo de arriba.
//!
//! ## Explícitamente fuera de alcance v1
//! (ver sesión de planeación con `iskandar-planificador`; no implementar
//! nada de esto, ni como TODO parcial):
//! - Puerto 3050 expuesto a red: requeriría perspectiva de red externa
//!   (escaneo desde fuera del host), que Iskandar no tiene en v1.
//! - `.fdb` sin cifrar en disco: requeriría acceso al filesystem remoto del
//!   servidor Firebird, que Iskandar no tiene (solo habla el protocolo de
//!   la API/DLL).
//! - Enumeración de usuarios Firebird / "un solo super-usuario": requeriría
//!   FFI nueva contra el Services API de Firebird, fuera del alcance de
//!   "sin FFI nueva" de este v1.

use std::sync::Arc;

use async_trait::async_trait;
use iskandar_core::{
    AuditError, AuditReport, Disposition, Finding, FindingId, IskandarError, Remediation,
    Reverify, SecurityAudit, Severity,
};

use crate::dll::MicrosipDll;
use crate::models::MicrosipConfig;
use crate::provider::run_blocking;

const F_FACTORY_CREDS_ACTIVE: FindingId = FindingId::new("F-MSIP-FACTORY-CREDS-ACTIVE");
const F_FACTORY_CREDS_CONFIG: FindingId = FindingId::new("F-MSIP-FACTORY-CREDS-CONFIG");

/// Credencial de fábrica de Firebird, documentada públicamente por Firebird
/// mismo (no es un secreto de Microsip). El probe activo es la señal fuerte
/// precisamente porque este string es de conocimiento público.
const SYSDBA_USUARIO: &str = "SYSDBA";
const SYSDBA_PASSWORD_FABRICA: &str = "masterkey";

pub(crate) struct SecurityMicrosip {
    pub(crate) dll: Arc<MicrosipDll>,
    pub(crate) config: MicrosipConfig,
}

#[async_trait]
impl SecurityAudit for SecurityMicrosip {
    async fn security_audit(&self) -> Result<AuditReport, AuditError> {
        let mut findings = Vec::new();

        if config_usa_credenciales_de_fabrica(&self.config) {
            findings.push(finding_factory_creds_config());
        }

        if probe_factory_creds_activo(&self.dll, &self.config).await? {
            findings.push(finding_factory_creds_active(&self.config.db_path));
        }

        Ok(AuditReport { provider: "microsip".into(), findings })
    }
}

/// Señal débil: ¿la config LOCAL de Iskandar (no el Firebird de destino)
/// también usa la pareja de fábrica? Comparación literal de `password`
/// (sin truncar a 8 caracteres) porque esto es solo una pista adicional,
/// no la prueba — la prueba real es `probe_factory_creds_activo`.
fn config_usa_credenciales_de_fabrica(config: &MicrosipConfig) -> bool {
    config.usuario.eq_ignore_ascii_case(SYSDBA_USUARIO) && config.password == SYSDBA_PASSWORD_FABRICA
}

/// Probe activo: intenta conectar al Firebird real con la credencial de
/// fábrica, sin importar qué credencial tenga configurada Iskandar. Cierra
/// la conexión de inmediato, éxito o no.
///
/// Que falle NO basta para concluir que la credencial fue rechazada: ver
/// [`acepta_credencial_de_fabrica`].
///
/// VALIDADO EN VIVO (2026-09-03) contra `ApiMicrosip2025.dll` y un Firebird
/// real (`TEST_PRUEBAS.FDB`, target `i686-pc-windows-msvc`):
/// - Credencial de fábrica correcta → `connect()` tiene éxito, `disconnect()`
///   limpio, sin colgarse.
/// - Credencial incorrecta → `DBConnect` regresa en ~0.24s con
///   `IskandarError::Provider { code: 4, message: "...El nombre de usuario o
///   la contraseña son inválidos..." }`, sin `panic!` y sin colgar el proceso.
async fn probe_factory_creds_activo(
    dll: &Arc<MicrosipDll>,
    config: &MicrosipConfig,
) -> Result<bool, AuditError> {
    let dll = dll.clone();
    let config = config.clone();

    run_blocking(move || {
        acepta_credencial_de_fabrica(&config, |usuario, password| {
            let handle = dll.connect(&config.db_path, usuario, password)?;
            dll.disconnect(handle).ok();
            Ok(())
        })
    })
    .await
    .map_err(|e| AuditError::Unreachable(e.to_string()))
}

/// Decide si el servidor acepta la credencial de fábrica. `conectar` recibe
/// usuario y contraseña, e intenta abrir y cerrar una conexión.
///
/// `DBConnect` devuelve `IskandarError::Provider` tanto si Firebird rechaza la
/// credencial como si está apagado o la ruta no existe. Para distinguirlo sin
/// depender del código ni del texto del error, se prueba también la credencial
/// configurada:
/// - si entra, el servidor responde y rechazó la de fábrica: `Ok(false)`;
/// - si tampoco entra, no se comprobó nada: se devuelve ese error, para que
///   la auditoría falle en vez de dar un falso "sin hallazgos".
fn acepta_credencial_de_fabrica(
    config: &MicrosipConfig,
    mut conectar: impl FnMut(&str, &str) -> Result<(), IskandarError>,
) -> Result<bool, IskandarError> {
    match conectar(SYSDBA_USUARIO, SYSDBA_PASSWORD_FABRICA) {
        Ok(()) => Ok(true),
        Err(IskandarError::Provider { .. }) => {
            conectar(&config.usuario, &config.password).map(|()| false)
        }
        Err(e) => Err(e),
    }
}

fn finding_factory_creds_active(db_path: &str) -> Finding {
    Finding {
        id: F_FACTORY_CREDS_ACTIVE,
        title: "El Firebird de destino acepta la contraseña de fábrica de SYSDBA".into(),
        detail: "Se intentó conectar al Firebird configurado usando la credencial de \
                 fábrica SYSDBA/masterkey (documentada públicamente por Firebird, no un \
                 secreto de Microsip) y la conexión tuvo éxito. Cualquiera con acceso de \
                 red al puerto de Firebird puede autenticarse como superusuario sin \
                 conocer ninguna credencial real, sin importar qué credencial tenga \
                 configurada Iskandar. Conectarse a un sistema así vuelve a Iskandar (y a \
                 sus demás tenants) superficie de ataque."
            .into(),
        severity: Severity::Critical,
        disposition: Disposition::Blocking,
        remediation: Remediation {
            summary: "Cambiar la contraseña de SYSDBA en el Firebird de destino".into(),
            steps: vec![
                "Detener temporalmente el acceso de red al servicio de Firebird si es \
                 posible mientras se hace el cambio."
                    .into(),
                "Identificar qué otros sistemas entran a ese servidor como SYSDBA: la \
                 contraseña es de todo el servidor Firebird, no de una sola base, y al \
                 cambiarla dejarán de conectarse hasta que se actualicen."
                    .into(),
                "Cambiar la contraseña de SYSDBA por una fuerte. En Firebird 3 o \
                 posterior, conectado con `isql` como SYSDBA: `ALTER USER SYSDBA SET \
                 PASSWORD '<nueva>';` (si `UserManager` en firebird.conf lista varios \
                 plugins, repetirlo con `USING PLUGIN <plugin>` para cada uno). En \
                 versiones anteriores, usar `gsec`."
                    .into(),
                "Si el servidor usa autenticación heredada (Legacy_Auth, la de las versiones \
                 anteriores a Firebird 3), solo cuentan los primeros 8 caracteres: deben ser fuertes \
                 por sí solos."
                    .into(),
                "Actualizar la contraseña que usa Iskandar: la variable de entorno \
                 ISKANDAR_MICROSIP_PASSWORD si está definida (tiene prioridad) o \
                 `[providers.microsip].password` en la configuración."
                    .into(),
                "Volver a correr `iskandar audit --provider microsip` y confirmar que \
                 este hallazgo desaparece."
                    .into(),
            ],
            reverify: Reverify::ReRunCheck,
        },
        evidence: Some(format!("SYSDBA acepta la contraseña de fábrica en {db_path}")),
        // Blocking: estructuralmente no waiveable (ver doc de `Finding::waived`
        // en iskandar-core) — no tiene sentido ni siquiera poblarlo aquí.
        waived: None,
    }
}

fn finding_factory_creds_config() -> Finding {
    Finding {
        id: F_FACTORY_CREDS_CONFIG,
        title: "La configuración local de Iskandar también usa la pareja de fábrica".into(),
        detail: "`[providers.microsip].usuario`/`password` en la configuración de Iskandar \
                 coinciden con la pareja de fábrica SYSDBA/masterkey. Esto es una señal \
                 débil (es una comparación literal de la configuración: no prueba nada \
                 sobre el Firebird de destino), \
                 pero indica que Iskandar mismo no está usando una credencial dedicada."
            .into(),
        severity: Severity::High,
        disposition: Disposition::Informational,
        remediation: Remediation {
            summary: "Usar una credencial de aplicación dedicada, no SYSDBA/masterkey".into(),
            steps: vec![
                "Crear un usuario de Firebird dedicado para Iskandar (no SYSDBA) con solo \
                 los permisos que necesita."
                    .into(),
                "Actualizar `[providers.microsip].usuario`/`password` en la configuración \
                 de Iskandar (o ISKANDAR_MICROSIP_PASSWORD, que tiene prioridad)."
                    .into(),
            ],
            reverify: Reverify::ReRunCheck,
        },
        evidence: Some(
            "MicrosipConfig.usuario == 'SYSDBA' (case-insensitive) y password == \
             'masterkey' (comparación literal, sin truncar)"
                .into(),
        ),
        // Informational: sí puede llevar waiver — se rellena en
        // iskandar-cli al cargar iskandar.waivers.toml, no aquí (este
        // módulo no sabe de archivos de waiver).
        waived: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> MicrosipConfig {
        serde_json::from_value(serde_json::json!({
            "dll_path": "ApiMicrosip.dll",
            "db_path": "PRUEBAS.FDB",
            "usuario": "ISKANDAR",
            "password": "configurada",
        }))
        .unwrap()
    }

    fn rechazo() -> IskandarError {
        IskandarError::Provider { code: 4, message: "no se pudo conectar".into() }
    }

    #[test]
    fn detecta_la_credencial_de_fabrica_activa() {
        let r = acepta_credencial_de_fabrica(&config(), |usuario, password| {
            assert_eq!((usuario, password), (SYSDBA_USUARIO, SYSDBA_PASSWORD_FABRICA));
            Ok(())
        });
        assert!(r.unwrap());
    }

    #[test]
    fn solo_descarta_la_de_fabrica_si_entra_la_configurada() {
        let r = acepta_credencial_de_fabrica(&config(), |usuario, password| {
            if (usuario, password) == ("ISKANDAR", "configurada") { Ok(()) } else { Err(rechazo()) }
        });
        assert!(!r.unwrap());
    }

    #[test]
    fn sin_ninguna_conexion_es_error() {
        let r = acepta_credencial_de_fabrica(&config(), |_, _| Err(rechazo()));
        assert!(matches!(r, Err(IskandarError::Provider { code: 4, .. })));
    }

    #[test]
    fn si_la_dll_falla_no_hace_otro_intento() {
        let mut intentos = 0;
        let r = acepta_credencial_de_fabrica(&config(), |_, _| {
            intentos += 1;
            Err(IskandarError::Connection("NewDB() falló".into()))
        });
        assert!(matches!(r, Err(IskandarError::Connection(_))));
        assert_eq!(intentos, 1);
    }
}
