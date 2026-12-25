//! Tipos transversales: identidad, país, moneda, renglones.

use std::fmt;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::{IskandarError, Result};

/// Identificador universal de entidades.
///
/// Los ERPs de escritorio (Microsip, Aspel, CONTPAQi) usan enteros de
/// Firebird/SQL; los ERPs cloud (Siigo, Alegra, Defontana) usan UUIDs o
/// strings. El core soporta ambos para no castigar a ningún provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EntidadId {
    Numerico(i64),
    Texto(String),
}

impl EntidadId {
    /// Interpreta un string (p. ej. un segmento de URL): si parsea como
    /// entero es `Numerico`, si no, `Texto`.
    pub fn parse(s: &str) -> Self {
        s.parse::<i64>()
            .map(EntidadId::Numerico)
            .unwrap_or_else(|_| EntidadId::Texto(s.to_string()))
    }

    pub fn como_i64(&self) -> Option<i64> {
        match self {
            EntidadId::Numerico(n) => Some(*n),
            EntidadId::Texto(_) => None,
        }
    }
}

impl From<i64> for EntidadId {
    fn from(n: i64) -> Self {
        EntidadId::Numerico(n)
    }
}

impl From<&str> for EntidadId {
    fn from(s: &str) -> Self {
        EntidadId::Texto(s.to_string())
    }
}

impl fmt::Display for EntidadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EntidadId::Numerico(n) => write!(f, "{n}"),
            EntidadId::Texto(s) => write!(f, "{s}"),
        }
    }
}

/// Países del alcance continental de Iskandar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pais {
    Mexico,
    Guatemala,
    ElSalvador,
    Honduras,
    Nicaragua,
    CostaRica,
    Panama,
    RepublicaDominicana,
    Colombia,
    Venezuela,
    Ecuador,
    Peru,
    Bolivia,
    Chile,
    Argentina,
    Paraguay,
    Uruguay,
    Brasil,
}

/// Monedas ISO 4217 de la región (más USD, que circula en varias).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Moneda {
    MXN,
    GTQ,
    HNL,
    NIO,
    CRC,
    PAB,
    DOP,
    COP,
    VES,
    PEN,
    BOB,
    CLP,
    ARS,
    PYG,
    UYU,
    BRL,
    USD,
}

/// Identificador fiscal según país: RFC (México), NIT (Colombia,
/// Guatemala), RUC (Perú, Ecuador, Paraguay), RUT (Chile, Uruguay),
/// CUIT (Argentina), CNPJ (Brasil).
///
/// La validación de formato es responsabilidad de cada provider — cada
/// autoridad fiscal tiene sus propias reglas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdFiscal {
    pub pais: Pais,
    pub valor: String,
}

/// Renglón de documento (factura, pedido, orden de compra).
///
/// Dinero y cantidades en `Decimal` — nunca `f64`: estos números
/// terminan en comprobantes fiscales.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renglon {
    pub articulo_id: EntidadId,
    pub unidades: Decimal,
    /// `None` deja que el ERP determine el precio según sus políticas
    /// (en Microsip equivale a pasar -1 a `RenglonFactura`).
    pub precio_unitario: Option<Decimal>,
    /// Porcentaje de descuento; `None` = el que dicte el ERP.
    pub descuento_pctje: Option<Decimal>,
    pub notas: Option<String>,
}

/// Traduce `limite` y `pagina` de un filtro a cuántos resultados traer y
/// cuántos saltar. Las páginas empiezan en 1.
pub fn ventana(limite: Option<u32>, pagina: Option<u32>) -> Result<(u32, u64)> {
    let limite = limite.unwrap_or(500);
    match pagina.unwrap_or(1) {
        0 => Err(IskandarError::Validation("pagina empieza en 1".into())),
        n => Ok((limite, u64::from(limite) * u64::from(n - 1))),
    }
}

/// Deja un texto en minúsculas y sin acentos, para comparar nombres: en un
/// mismo catálogo hay "Jiménez" y "JIMENEZ". La ñ también queda como n.
pub fn minusculas_sin_acentos(texto: &str) -> String {
    texto
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' => Some('u'),
            'ñ' => Some('n'),
            'ç' => Some('c'),
            // El acento como carácter aparte, que es otra forma de escribir "é".
            '\u{300}'..='\u{36f}' => None,
            _ => Some(c),
        })
        .collect()
}

/// Quita los guiones y espacios de un identificador fiscal, para compararlo:
/// cada quien los captura distinto. Un texto con solo separadores se queda
/// igual, porque vacío coincidiría con todos.
pub fn sin_separadores(id_fiscal: &str) -> String {
    let limpio: String = id_fiscal
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .collect();
    if limpio.is_empty() {
        return id_fiscal.to_string();
    }
    limpio
}

/// Campos específicos del ERP que no mapean al modelo universal.
pub type Extra = serde_json::Map<String, serde_json::Value>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ventana_segun_limite_y_pagina() {
        assert_eq!(ventana(None, None).unwrap(), (500, 0));
        assert_eq!(ventana(Some(20), Some(3)).unwrap(), (20, 40));
        assert_eq!(
            ventana(Some(u32::MAX), Some(u32::MAX)).unwrap().1,
            18446744060824649730
        );
        assert!(ventana(None, Some(0)).is_err());
    }

    #[test]
    fn los_nombres_se_comparan_sin_mayusculas_ni_acentos() {
        for nombre in ["Jiménez", "JIMÉNEZ", "jimenez", "Jime\u{301}nez"] {
            assert_eq!(minusculas_sin_acentos(nombre), "jimenez");
        }
        assert_eq!(minusculas_sin_acentos("ÑANDÚ 3/4”"), "nandu 3/4”");
    }

    #[test]
    fn el_identificador_fiscal_se_compara_sin_separadores() {
        for rfc in ["XAXX010101000", "XAXX-010101-000", " XAXX 010101 000"] {
            assert_eq!(sin_separadores(rfc), "XAXX010101000");
        }
        assert_eq!(sin_separadores(" - "), " - ");
    }

    /// Ignorarlo dejaría que el ERP pusiera otro precio.
    #[test]
    fn un_campo_mal_escrito_se_rechaza() {
        let renglon = |precio| format!(r#"{{"articulo_id": 1, "unidades": 1, "{precio}": 5}}"#);
        assert!(serde_json::from_str::<Renglon>(&renglon("precio_unitario")).is_ok());
        assert!(serde_json::from_str::<Renglon>(&renglon("precio")).is_err());
    }
}
