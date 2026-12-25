//! Implementación de `InventarioModule` para Microsip.
//!
//! Lee ARTICULOS (PK: ARTICULO_ID INTEGER) con LEFT JOIN a PRECIOS_ARTICULOS
//! (filtrado a la lista "Precio de lista" vía PRECIOS_EMPRESA.ID_INTERNO='L')
//! para obtener `precio_lista`. Verificado en vivo contra 172.20.10.185
//! (ver Contexto/MEMORIA_AGENTES.md):
//! - `PRECIOS_EMPRESA` tiene 2 filas reales: PRECIO_EMPRESA_ID=42
//!   NOMBRE="Precio de lista" ID_INTERNO='L', y 43 "Precio mínimo" ID_INTERNO='M'.
//!   `ID_INTERNO='L'` es la convención estándar de Microsip para el precio
//!   de lista general y es estable entre instalaciones (a diferencia del id
//!   numérico 42, que es local a esta base) — mismo patrón que
//!   `ES_DIR_PPAL='S'` en clientes.rs: el filtro va en la cláusula ON.
//! - `PRECIOS_ARTICULOS` estaba vacía (0 filas) al momento de escribir esto,
//!   así que la escala del campo `PRECIO` (BIGINT) no pudo verificarse
//!   empíricamente contra una fila real. Ver `ESCALA_PRECIOS` abajo.
//!
//! `clave`: confirmado que ARTICULOS no tiene ninguna columna de clave
//! (41 columnas revisadas) — fuera de alcance.
//!
//! `existencia`: PENDIENTE, fuera de alcance de este cambio. EXIS_DISCRETOS
//! solo aplica a artículos "discretos" (con seguimiento por serie/lote vía
//! ARTICULOS_DISCRETOS, también vacía) — no es el mecanismo correcto para
//! artículos normales (ES_ALMACENABLE). La existencia general vive en
//! SALDOS_IN (ledger mensual ARTICULO_ID+ALMACEN_ID+ANO+MES con
//! ENTRADAS_UNIDADES/SALIDAS_UNIDADES), que requiere agregar sobre el
//! histórico para derivar un "stock actual" — diseño propio, con su propia
//! pregunta de escala de unidades, que merece su propio ciclo de
//! exploración de esquema antes de implementarse. Ver MEMORIA_AGENTES.md.

use std::sync::Arc;

use async_trait::async_trait;
use iskandar_core::{
    models::{
        minusculas_sin_acentos, ventana, Articulo, DocumentoInventario, EntidadId, FiltroArticulos,
        NuevaEntrada, NuevaSalida,
    },
    IskandarError, InventarioModule, Result,
};

use crate::dll::{MicrosipDll, RowReader};
use crate::models::MicrosipConfig;
use crate::provider::run_blocking;
use crate::texto::sql_sin_acentos;

pub struct ArticulosMicrosip {
    pub(crate) dll: Arc<MicrosipDll>,
    pub(crate) config: MicrosipConfig,
}

/// Escala del campo `PRECIO` de PRECIOS_ARTICULOS (BIGINT sin punto decimal).
///
/// SUPUESTO NO VERIFICADO: PRECIOS_ARTICULOS estaba vacía en 172.20.10.185
/// al implementar este mapeo, así que no hay fila real contra la que
/// comparar. escala=2 por analogía con los campos monetarios BIGINT de
/// DOCTOS_VE (ESCALA_MONTOS en provider.rs), donde SÍ está confirmado en
/// vivo (150000 = $1500.00, IVA 16% exacto). Es una constante separada
/// a propósito — precios y montos de factura son dominios distintos que
/// podrían divergir. VALIDAR contra una fila cruda de PRECIOS_ARTICULOS
/// en cuanto existan datos (deuda registrada en MEMORIA_AGENTES.md).
const ESCALA_PRECIOS: u32 = 2;

fn map_row(row: &RowReader) -> Result<Articulo> {
    let articulo_id = row.int_field("ARTICULO_ID")?;
    Ok(Articulo {
        id: EntidadId::Numerico(articulo_id as i64),
        nombre: row.str_field("NOMBRE")?,
        clave: None,
        precio_lista: row.opt_dec("PRECIO", ESCALA_PRECIOS),
        existencia: None,
        extra: Default::default(),
    })
}

/// SQL y parámetros de una página de artículos.
fn consulta(filtro: &FiltroArticulos) -> Result<(String, Vec<(&'static str, String)>)> {
    let (limite, saltar) = ventana(filtro.limite, filtro.pagina)?;
    // El valor se pasa como parámetro enlazado — nunca interpolado.
    let (condicion, params) = match &filtro.texto {
        None => (String::new(), vec![]),
        Some(texto) => (
            format!("AND {} CONTAINING :texto", sql_sin_acentos("a.NOMBRE")),
            vec![("texto", minusculas_sin_acentos(texto))],
        ),
    };
    // limite y saltar son enteros de Rust, seguro interpolarlos. El id
    // desempata los nombres repetidos: sin él, dos páginas podrían traer al
    // mismo.
    //
    // LEFT JOIN a PRECIOS_ARTICULOS filtrado (en el ON, no en el WHERE,
    // mismo patrón que ES_DIR_PPAL en clientes.rs) a la lista de precios
    // cuya PRECIOS_EMPRESA.ID_INTERNO = 'L' ("Precio de lista"). Un
    // artículo sin fila en esa lista queda con pa.PRECIO = NULL →
    // precio_lista = None (nunca 0).
    let sql = format!(
        "SELECT FIRST {limite} SKIP {saltar} a.ARTICULO_ID, a.NOMBRE, pa.PRECIO \
         FROM ARTICULOS a \
         LEFT JOIN PRECIOS_ARTICULOS pa \
             ON pa.ARTICULO_ID = a.ARTICULO_ID \
             AND pa.PRECIO_EMPRESA_ID = ( \
                 SELECT pe.PRECIO_EMPRESA_ID FROM PRECIOS_EMPRESA pe \
                 WHERE pe.ID_INTERNO = 'L') \
         WHERE a.ESTATUS = 'A' {condicion} \
         ORDER BY a.NOMBRE, a.ARTICULO_ID"
    );
    Ok((sql, params))
}

#[async_trait]
impl InventarioModule for ArticulosMicrosip {
    async fn articulos(&self, filtro: FiltroArticulos) -> Result<Vec<Articulo>> {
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

    async fn entrada(&self, _entrada: NuevaEntrada) -> Result<DocumentoInventario> {
        Err(IskandarError::NotImplemented(
            "microsip::inventario::entrada — flujo NuevaEntrada/RenglonEntrada/AplicaEntrada pendiente",
        ))
    }

    async fn salida(&self, _salida: NuevaSalida) -> Result<DocumentoInventario> {
        Err(IskandarError::NotImplemented(
            "microsip::inventario::salida — flujo NuevaSalida/RenglonSalida/AplicaSalida pendiente",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buscar(texto: Option<&str>) -> (String, Vec<(&'static str, String)>) {
        consulta(&FiltroArticulos {
            texto: texto.map(Into::into),
            limite: Some(20),
            pagina: Some(3),
        })
        .unwrap()
    }

    #[test]
    fn busca_por_nombre_sin_acentos() {
        let (sql, params) = buscar(Some("BALÓN"));
        assert_eq!(params, [("texto", "balon".to_string())]);
        assert!(sql.contains("a.ESTATUS = 'A' AND "), "{sql}");
        assert!(sql.contains("CONTAINING :texto ORDER"), "{sql}");
    }

    #[test]
    fn sin_texto_trae_la_pagina_sin_filtrar() {
        let (sql, params) = buscar(None);
        assert!(params.is_empty() && !sql.contains("CONTAINING"), "{sql}");
        assert!(sql.contains("FIRST 20 SKIP 40"), "{sql}");
    }
}
