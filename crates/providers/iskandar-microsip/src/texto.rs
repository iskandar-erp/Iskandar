//! Conversión del texto que entrega `ApiMicrosip.dll` y comparación del que
//! está guardado en la base.

use encoding_rs::WINDOWS_1252;
use iskandar_core::{IskandarError, Result};
use rust_decimal::Decimal;

/// Decodifica un buffer de la DLL hasta su primer NUL (o completo si no hay).
///
/// Microsip entrega los acentos en Windows-1252. Si los bytes ya son UTF-8
/// válido se respetan, por si la base o la conexión usan ese charset: un
/// texto real en Windows-1252 con acentos casi nunca es UTF-8 válido.
pub(crate) fn decodificar(buf: &[u8]) -> String {
    let fin = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let bytes = &buf[..fin];
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
    }
}

/// Interpreta un importe tal como lo entrega la DLL: en pesos, con punto y
/// sin ceros finales ("350", "17.9"). No lleva ninguna escala, sin importar
/// que Firebird lo guarde como NUMERIC(18,2) o NUMERIC(18,6).
///
/// Verificado el 2026-12-24 con una base de pruebas, comparando el texto de la
/// DLL con los valores guardados en PRECIOS_ARTICULOS y DOCTOS_VE.
///
/// Se devuelve con 2 decimales como mínimo. Un texto que no se entiende es
/// error: tomarlo por "sin dato" ocultaría un importe que sí existe.
pub(crate) fn importe(campo: &str, texto: &str) -> Result<Decimal> {
    let mut valor: Decimal = texto.trim().parse().map_err(|_| {
        IskandarError::Validation(format!("importe no numérico en {campo}: {texto:?}"))
    })?;
    if valor.scale() < 2 {
        valor.rescale(2);
    }
    Ok(valor)
}

/// Expresión SQL para buscar en `columna` con `CONTAINING` sin distinguir
/// mayúsculas ni acentos; ñ y n también son iguales.
///
/// - Pasa por NONE para tomar los bytes tal cual. Convertir de ISO8859_1 a
///   WIN1252 falla con un solo registro que tenga comillas de Word (`3/4”`),
///   y con él fallaría toda la búsqueda.
/// - WIN_PTBR viene con Firebird. Las colaciones UNICODE dependen además de la
///   versión de ICU, y son más lentas.
/// - El parámetro que se compare toma este mismo tipo, así que no necesita
///   CAST. El largo solo tiene que superar al de la columna y al del texto.
///
/// Probada en Firebird 3.0.10 y 5.0.3. SUPUESTO NO VERIFICADO: que la DLL la
/// acepta, y que la base no es UTF8; ahí no encontraría los nombres con acento.
pub(crate) fn sql_sin_acentos(columna: &str) -> String {
    format!(
        "CAST(CAST({columna} AS VARCHAR(1000) CHARACTER SET NONE) \
         AS VARCHAR(1000) CHARACTER SET WIN1252) COLLATE WIN_PTBR"
    )
}

#[cfg(test)]
mod tests {
    use super::{decodificar, importe};

    /// Textos reales de la DLL. Antes se dividían entre 100 y los que llevan
    /// punto se perdían.
    #[test]
    fn los_importes_llegan_en_pesos() {
        for (texto, esperado) in [
            ("350", "350.00"),
            ("17.9", "17.90"),
            ("2613.75", "2613.75"),
            ("66.123456", "66.123456"),
            ("-10.5", "-10.50"),
            ("0", "0.00"),
        ] {
            assert_eq!(importe("PRECIO", texto).unwrap().to_string(), esperado);
        }
    }

    #[test]
    fn un_importe_que_no_se_entiende_es_error() {
        for texto in ["", "17,9", "1,700.00", "1.700,00", "$350", "<error>"] {
            let e = importe("PRECIO", texto).unwrap_err().to_string();
            assert!(e.contains("PRECIO"), "{texto}: {e}");
        }
    }

    #[test]
    fn decodifica_windows_1252() {
        assert_eq!(decodificar(b"Art\xEDculos\0basura"), "Artículos");
        assert_eq!(decodificar(b"PE\xD1A \x80"), "PEÑA €");
    }

    #[test]
    fn respeta_utf8_y_ascii() {
        assert_eq!(decodificar("Artículos".as_bytes()), "Artículos");
        assert_eq!(decodificar(b"La Jugada\0\0"), "La Jugada");
        assert_eq!(decodificar(b"\0"), "");
    }
}
