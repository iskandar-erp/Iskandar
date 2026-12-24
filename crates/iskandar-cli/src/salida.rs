//! Presentación en texto de los resultados de [`crate::operaciones`].
//!
//! Aquí solo se da formato: la salida `--json` serializa los mismos
//! resultados con serde, sin pasar por este módulo.

use std::fmt::Write as _;

use iskandar_core::{AuditReport, Finding};
use serde::Serialize;

use crate::operaciones::{Conexion, Esquema, EstadoConexion};

/// JSON indentado y solo con ASCII. PowerShell decodifica lo que recibe por
/// pipe con la página de códigos de la consola (p. ej. 850), lo que dañaría
/// en silencio los acentos de los datos si se escribieran en UTF-8.
pub fn json_ascii<T: Serialize>(valor: &T) -> serde_json::Result<String> {
    let json = serde_json::to_string_pretty(valor)?;
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            // Fuera de una cadena JSON nunca hay caracteres no ASCII.
            for unidad in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unidad:04x}");
            }
        }
    }
    Ok(out)
}

pub fn formatear_conexion(estado: &EstadoConexion) -> String {
    let conexion = match &estado.conexion {
        Conexion { ok: true, .. } => "OK".to_string(),
        Conexion { error, .. } => {
            format!("FALLÓ — {}", error.as_deref().unwrap_or("sin detalle"))
        }
    };
    // `Capacidades` son solo booleanos: serializarla no puede fallar.
    let capacidades = serde_json::to_string(&estado.capacidades).unwrap_or_default();
    format!(
        "provider:    {} v{}\ncapacidades: {capacidades}\nconexión:    {conexion}\n",
        estado.provider, estado.version
    )
}

pub fn formatear_esquema(esquema: &Esquema) -> String {
    let mut out = String::new();
    match esquema {
        Esquema::Tablas { tablas } => {
            let _ = writeln!(out, "{} tablas encontradas:\n", tablas.len());
            for t in tablas {
                let _ = writeln!(out, "  {t}");
            }
        }
        Esquema::Valores { tabla, campo, valores } => {
            let _ = writeln!(out, "Valores distintos de {tabla}.{campo} ({}):\n", valores.len());
            for v in valores {
                let _ = writeln!(out, "  {v:?}");
            }
        }
        Esquema::Muestra { tabla, filas } => {
            let _ = writeln!(out, "{} fila(s) de muestra de {tabla}:\n", filas.len());
            for (i, fila) in filas.iter().enumerate() {
                let _ = writeln!(out, "--- fila {} ---", i + 1);
                for (campo, valor) in &fila.0 {
                    let _ = writeln!(out, "  {campo:<30} {valor:?}");
                }
                let _ = writeln!(out);
            }
        }
        Esquema::Columnas { tabla, columnas } => {
            let _ = writeln!(out, "Tabla: {tabla}\n");
            let _ = writeln!(out, "  {:<35} TIPO", "CAMPO");
            let _ = writeln!(out, "  {}", "-".repeat(55));
            for c in columnas {
                let _ = writeln!(out, "  {:<35} {}", c.nombre, c.tipo);
            }
        }
    }
    out
}

/// Formato legible del reporte, agrupado por severidad (más grave primero)
/// y con la remediación completa de cada hallazgo. Usado tanto por
/// `iskandar audit` (stdout) como por el gate de `serve` (stderr).
pub fn formatear_reporte(report: &AuditReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "provider:  {}", report.provider);
    let _ = writeln!(out, "hallazgos: {}", report.findings.len());
    let _ = writeln!(out);

    if report.findings.is_empty() {
        let _ = writeln!(out, "(sin hallazgos)");
    }

    // Bloqueantes primero, luego por severidad descendente — es el orden
    // en que a un operador le urge leerlos.
    let mut ordenados: Vec<&Finding> = report.findings.iter().collect();
    ordenados.sort_by_key(|f| (!f.is_blocking(), std::cmp::Reverse(f.severity)));

    for f in ordenados {
        let disp = if f.is_blocking() { "BLOCKING" } else { "informational" };
        let _ = writeln!(out, "[{:?} / {disp}] {} ({})", f.severity, f.title, f.id.0);
        let _ = writeln!(out, "  {}", f.detail);
        if let Some(ev) = &f.evidence {
            let _ = writeln!(out, "  evidencia: {ev}");
        }
        if let Some(w) = &f.waived {
            let _ = writeln!(out, "  WAIVER otorgado {} — {}", w.granted_at, w.note);
        }
        let _ = writeln!(out, "  remediación: {}", f.remediation.summary);
        for (i, paso) in f.remediation.steps.iter().enumerate() {
            let _ = writeln!(out, "    {}. {paso}", i + 1);
        }
        let _ = writeln!(out, "  re-verificación: {:?}", f.remediation.reverify);
        let _ = writeln!(out);
    }

    match report.gate() {
        iskandar_core::GateOutcome::Clear => {
            let _ = writeln!(out, "gate: CLEAR");
        }
        iskandar_core::GateOutcome::Blocked { blockers } => {
            let ids: Vec<&str> = blockers.iter().map(|b| b.0).collect();
            let _ = writeln!(out, "gate: BLOCKED — bloqueantes: {ids:?}");
        }
    }

    out
}
