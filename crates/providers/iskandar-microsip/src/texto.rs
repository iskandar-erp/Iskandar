//! Conversión del texto que entrega `ApiMicrosip.dll`.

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
