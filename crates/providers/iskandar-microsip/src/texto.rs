//! Conversión del texto que entrega `ApiMicrosip.dll` y comparación del que
//! está guardado en la base.

use encoding_rs::WINDOWS_1252;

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
    use super::decodificar;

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
