//! Implementación de `ClientesModule` para Microsip.
//!
//! Lee CLIENTES (PK: CLIENTE_ID INTEGER) con LEFT JOIN a DIRS_CLIENTES
//! para obtener RFC_CURP, TELEFONO1 y EMAIL de la dirección principal
//! (ES_DIR_PPAL = 'S').

use std::sync::Arc;

use async_trait::async_trait;
use iskandar_core::{
    models::{
        minusculas_sin_acentos, sin_separadores, ventana, Cliente, EntidadId, FiltroClientes,
        IdFiscal, NuevoCliente, Pais,
    },
    ClientesModule, IskandarError, Result,
};

use crate::dll::{MicrosipDll, RowReader};
use crate::models::MicrosipConfig;
use crate::provider::run_blocking;
use crate::texto::sql_sin_acentos;

pub struct ClientesMicrosip {
    pub(crate) dll: Arc<MicrosipDll>,
    pub(crate) config: MicrosipConfig,
}

fn map_row(row: &RowReader) -> Result<Cliente> {
    let cliente_id = row.int_field("CLIENTE_ID")?;
    Ok(Cliente {
        id: EntidadId::Numerico(cliente_id as i64),
        nombre: row.str_field("NOMBRE")?,
        id_fiscal: row
            .opt_str("RFC_CURP")
            .map(|r| IdFiscal { pais: Pais::Mexico, valor: r }),
        telefono: row.opt_str("TELEFONO1"),
        email: row.opt_str("EMAIL"),
        moneda: None,
        extra: Default::default(),
    })
}

/// SQL y parámetros de una página de clientes.
fn consulta(filtro: &FiltroClientes) -> Result<(String, Vec<(&'static str, String)>)> {
    let (limite, saltar) = ventana(filtro.limite, filtro.pagina)?;
    // El valor se pasa como parámetro enlazado — nunca interpolado.
    let (donde, params) = match &filtro.texto {
        None => (String::new(), vec![]),
        Some(texto) => {
            let nombre = sql_sin_acentos("c.NOMBRE");
            let rfc = sql_sin_acentos("REPLACE(REPLACE(d.RFC_CURP, '-', ''), ' ', '')");
            let texto = minusculas_sin_acentos(texto);
            let texto_rfc = sin_separadores(&texto);
            (
                format!("WHERE {nombre} CONTAINING :texto OR {rfc} CONTAINING :rfc"),
                vec![("texto", texto), ("rfc", texto_rfc)],
            )
        }
    };
    // limite y saltar son enteros de Rust, seguro interpolarlos. El id
    // desempata los nombres repetidos: sin él, dos páginas podrían traer al
    // mismo.
    let sql = format!(
        "SELECT FIRST {limite} SKIP {saltar} \
             c.CLIENTE_ID, c.NOMBRE, d.RFC_CURP, d.TELEFONO1, d.EMAIL \
         FROM CLIENTES c \
         LEFT JOIN DIRS_CLIENTES d \
             ON d.CLIENTE_ID = c.CLIENTE_ID AND d.ES_DIR_PPAL = 'S' \
         {donde} \
         ORDER BY c.NOMBRE, c.CLIENTE_ID"
    );
    Ok((sql, params))
}

#[async_trait]
impl ClientesModule for ClientesMicrosip {
    async fn listar(&self, filtro: FiltroClientes) -> Result<Vec<Cliente>> {
        let dll = self.dll.clone();
        let config = self.config.clone();

        let (sql, params) = consulta(&filtro)?;
        run_blocking(move || {
            let params: Vec<(&str, &str)> = params.iter().map(|(n, v)| (*n, v.as_str())).collect();
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(handle, &sql, &params, map_row);
            dll.disconnect(handle).ok();
            resultado
        })
        .await
    }

    async fn obtener(&self, id: &EntidadId) -> Result<Cliente> {
        let dll = self.dll.clone();
        let config = self.config.clone();

        // CLIENTE_ID es INTEGER en Firebird. Aceptamos Numerico o Texto parseable.
        let id_num: i64 = match id {
            EntidadId::Numerico(n) => *n,
            EntidadId::Texto(s) => s.parse::<i64>().map_err(|_| {
                IskandarError::Validation(format!(
                    "el id de cliente debe ser numérico, recibido: '{s}'"
                ))
            })?,
        };

        run_blocking(move || {
            // id_num es i64 — solo contiene dígitos — seguro interpolarlo en SQL.
            let sql = format!(
                "SELECT c.CLIENTE_ID, c.NOMBRE, d.RFC_CURP, d.TELEFONO1, d.EMAIL \
                 FROM CLIENTES c \
                 LEFT JOIN DIRS_CLIENTES d \
                     ON d.CLIENTE_ID = c.CLIENTE_ID AND d.ES_DIR_PPAL = 'S' \
                 WHERE c.CLIENTE_ID = {id_num}"
            );
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(handle, &sql, &[], map_row);
            dll.disconnect(handle).ok();
            resultado?
                .into_iter()
                .next()
                .ok_or_else(|| IskandarError::NotFound(format!("cliente #{id_num}")))
        })
        .await
    }

    async fn crear(&self, _cliente: NuevoCliente) -> Result<Cliente> {
        Err(IskandarError::NotImplemented("microsip::clientes::crear"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buscar(texto: Option<&str>) -> (String, Vec<(&'static str, String)>) {
        consulta(&FiltroClientes {
            texto: texto.map(Into::into),
            limite: Some(20),
            pagina: Some(3),
        })
        .unwrap()
    }

    /// En un mismo catálogo hay RFC con guiones, con espacios y sin ellos.
    #[test]
    fn busca_por_nombre_y_por_rfc_sin_separadores() {
        let (sql, params) = buscar(Some("Peña-010101 AB4"));
        assert_eq!(
            params,
            [
                ("texto", "pena-010101 ab4".to_string()),
                ("rfc", "pena010101ab4".to_string())
            ]
        );
        assert!(sql.contains("CONTAINING :texto OR"), "{sql}");
        assert!(sql.contains("CONTAINING :rfc ORDER"), "{sql}");
    }

    #[test]
    fn sin_texto_trae_la_pagina_sin_filtrar() {
        let (sql, params) = buscar(None);
        assert!(params.is_empty() && !sql.contains("CONTAINING"), "{sql}");
        assert!(sql.contains("FIRST 20 SKIP 40"), "{sql}");
    }
}
