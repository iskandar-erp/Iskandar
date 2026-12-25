//! Secretos que `serve --secretos-stdin` recibe por la entrada estándar.
//!
//! Permite que otro equipo arranque el servidor (p. ej. por SSH) y le
//! entregue la contraseña y el token sin dejarlos en disco ni en la línea de
//! comandos. Formato: una línea `CLAVE=valor` por secreto y una línea vacía
//! al final. Los mensajes de error nunca incluyen el contenido recibido.

use std::io::BufRead;

use crate::cliente::ENV_TOKEN;
use crate::config::AppConfig;

type Par = (String, String);

/// Lee hasta la línea vacía y deja el resto de la entrada sin consumir.
pub fn leer(mut entrada: impl BufRead) -> Result<Vec<Par>, String> {
    let mut pares: Vec<Par> = Vec::new();
    loop {
        let mut linea = String::new();
        let n = entrada
            .read_line(&mut linea)
            .map_err(|e| format!("no se pudieron leer los secretos de stdin: {e}"))?;
        if n == 0 {
            // Un envío cortado no debe pasar por completo.
            return Err("stdin se cerró antes de la línea vacía que termina los secretos".into());
        }
        // Solo el fin de línea: un espacio puede ser parte de la contraseña.
        let linea = linea.trim_end_matches(['\r', '\n']);
        if linea.is_empty() {
            return Ok(pares);
        }
        let numero = pares.len() + 1;
        match linea.split_once('=') {
            Some((clave, valor)) if !clave.is_empty() && !valor.is_empty() => {
                if pares.iter().any(|(c, _)| c == clave) {
                    return Err(format!("el secreto de la línea {numero} está repetido"));
                }
                pares.push((clave.into(), valor.into()));
            }
            _ => return Err(format!("la línea {numero} de los secretos no es CLAVE=valor")),
        }
    }
}

/// Pone los secretos en la configuración en memoria. Acepta
/// `ISKANDAR_API_TOKEN` e `ISKANDAR_<PROVIDER>_PASSWORD`.
///
/// `en_entorno` dice si una variable está definida: como el entorno tiene
/// prioridad sobre la configuración, el secreto recibido se ignoraría.
pub fn aplicar(
    pares: Vec<Par>,
    config: &mut AppConfig,
    en_entorno: impl Fn(&str) -> bool,
) -> Result<(), String> {
    for (i, (clave, valor)) in pares.into_iter().enumerate() {
        let provider = config
            .providers
            .iter_mut()
            .find(|(nombre, _)| clave == format!("ISKANDAR_{}_PASSWORD", nombre.to_uppercase()));
        if clave != ENV_TOKEN && provider.is_none() {
            return Err(format!(
                "la clave de la línea {} de los secretos no corresponde a {ENV_TOKEN} ni a \
                 ISKANDAR_<PROVIDER>_PASSWORD de un provider configurado",
                i + 1
            ));
        }
        if en_entorno(&clave) {
            return Err(format!("{clave} llegó por stdin y también está en el entorno: deja uno"));
        }
        match provider {
            Some((_, p)) => {
                p.0.insert("password".into(), valor.into());
            }
            None => config.server.token = Some(valor),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn config() -> AppConfig {
        toml::from_str("[providers.microsip]\nusuario = \"u\"\npassword = \"vieja\"\n").unwrap()
    }

    fn par(clave: &str, valor: &str) -> Par {
        (clave.into(), valor.into())
    }

    #[test]
    fn lee_hasta_la_linea_vacia() {
        let mut entrada = "A=x=y \r\nB=ñ\r\n\r\nresto".as_bytes();
        assert_eq!(leer(&mut entrada).unwrap(), [par("A", "x=y "), par("B", "ñ")]);
        let mut resto = String::new();
        entrada.read_to_string(&mut resto).unwrap();
        assert_eq!(resto, "resto");
    }

    #[test]
    fn rechaza_entradas_incompletas_sin_mostrar_su_contenido() {
        for texto in ["A=secreto\n", "secreto\n\n", "A=\n\n", "=secreto\n\n", "A=secreto\nA=b\n\n"] {
            let e = leer(texto.as_bytes()).unwrap_err();
            assert!(!e.contains("secreto\n") && !e.contains("=secreto"), "{e}");
        }
    }

    #[test]
    fn reemplaza_los_valores_de_la_configuracion() {
        let mut c = config();
        let pares = vec![par("ISKANDAR_MICROSIP_PASSWORD", "nueva"), par(ENV_TOKEN, "t")];
        aplicar(pares, &mut c, |_| false).unwrap();
        assert_eq!(c.providers["microsip"].0["password"], "nueva");
        assert_eq!(c.providers["microsip"].0["usuario"], "u");
        assert_eq!(c.server.token.as_deref(), Some("t"));
    }

    #[test]
    fn rechaza_claves_ajenas_y_conflictos_con_el_entorno() {
        let otra = vec![par("ISKANDAR_OTRO_PASSWORD", "p")];
        assert!(aplicar(otra, &mut config(), |_| false).is_err());
        let token = vec![par(ENV_TOKEN, "valor-t")];
        let e = aplicar(token, &mut config(), |c| c == ENV_TOKEN).unwrap_err();
        assert!(e.contains("entorno") && !e.contains("valor-t"), "{e}");
    }
}
