//! Implementación de `CxcModule` para Microsip.
//!
//! Crea créditos de Cuentas por Cobrar (cobros, notas de crédito, etc.)
//! vía el módulo "Servicios Cxc" de `ApiMicrosip.dll` (`ApiMspCxcExt.pas`).
//! El flujo FFI completo vive en `dll.rs::MicrosipDll::crear_credito`; este
//! archivo solo mapea el modelo universal `NuevoCredito` a los
//! parámetros nativos y construye el `Credito{id, folio}` de retorno.
//!
//! A diferencia de facturas (que reusan `FacturasMicrosip::obtener()`, ya
//! validado en vivo), el trait `CxcModule` no tiene ningún método de
//! lectura — se escribe aquí una query mínima nueva contra `DOCTOS_CC`,
//! con las columnas confirmadas en vivo con
//! `iskandar schema --provider microsip --tabla DOCTOS_CC`.
//!
//! ## Limitaciones conocidas de esta v1 (documentadas también en
//! `Contexto/MEMORIA_AGENTES.md`):
//! - Sin desglose de impuestos personalizado por cargo (`RenglonCreditoImpuestoCc`
//!   no se implementa): se usa siempre el desglose automático de Microsip.
//! - `TipoImporte` de `RenglonCreditoCc` fijo en `'R'` (importe explícito):
//!   los modos `'A'` (saldo por acreditar), `'L'` (liquidar por
//!   antigüedad) y `'S'` (liquidar saldo completo) quedan fuera de
//!   alcance, sin plumbing de override vía `extra`.
//! - Anticipos (`NuevoAnticipoCc`/`AplicaAnticipoCc`) completamente fuera
//!   de alcance: firma distinta, sin representación en el modelo universal.

use std::sync::Arc;

use async_trait::async_trait;
use iskandar_core::{
    models::{Credito, EntidadId, NuevoCredito},
    CxcModule, IskandarError, Result,
};

use chrono::Local;
use rust_decimal::Decimal;

use crate::dll::{AplicacionCreditoParams, CreditoParams, MicrosipDll, RowReader};
use crate::models::MicrosipConfig;
use crate::provider::{
    cobro_a_dll, entidad_id_a_i32, extra_dec, extra_i32, lista_de_parametros, o_automatico,
    run_blocking, validar_claves,
};

pub struct CxcMicrosip {
    pub(crate) dll: Arc<MicrosipDll>,
    pub(crate) config: MicrosipConfig,
}

// ============================================================================
// Defaults documentados de NuevoCreditoCc / RenglonCreditoCc
// (Api - Servicios Cxc - Refer.md). Mismo formato que provider.rs para
// NuevaFactura: cada default con cita textual o `SUPUESTO NO VERIFICADO`
// explícito.
// ============================================================================

/// 0 = cobrador asignado al cliente (Refer.md L312-313: "si el concepto
/// del crédito no integra comisiones, este dato no importa"). El modelo
/// universal `NuevoCredito` no tiene ningún campo de cobrador — solo
/// llega vía `extra.CobradorId`.
const DEFAULT_COBRADOR_ID: i32 = 0;
/// "" = folio automático (mismo sentinela documentado que en NuevaFactura).
const DEFAULT_FOLIO: &str = "";
/// "" = sin descripción (campo de texto libre, opcional).
const DEFAULT_DESCRIPCION: &str = "";
/// 0 = el cargo se identifica solo por `folio_cargo`. SUPUESTO NO
/// VERIFICADO (ver nota extensa en `dll::AplicacionCreditoParams::cargo_id`).
const DEFAULT_CARGO_ID: i32 = 0;
/// "" = sin folio de cargo explícito.
const DEFAULT_FOLIO_CARGO: &str = "";
/// -1.0 = "determinarlo automáticamente" (Refer.md L576). Override a 0.0
/// vía `extra.DsctoPpag` si la preferencia "Emitir CFDI de los cobros"
/// está activa (Refer.md L579-580) — aplica UNIFORME a todos los
/// renglones del crédito porque es una preferencia de empresa, no un
/// dato por-cargo (`AplicacionCargo` del modelo universal no trae este
/// campo).
const DEFAULT_DSCTO_PPAG: Decimal = Decimal::NEGATIVE_ONE;

/// Claves de `extra` que son parámetros de `NuevoCreditoCc` o de
/// `RenglonCreditoCc`. Las demás válidas están en [`CLAVES_LISTA_PARAMETROS`].
const CLAVES_EXTRA: &[&str] = &["CobradorId", "DsctoPpag"];

/// Claves de `extra` que, si están presentes, forman el objeto `PLHandle`
/// de `NuevoCreditoCc` (Refer.md, sección "Parámetros de la lista",
/// L320-452). Ninguna es obligatoria de forma incondicional para el caso
/// base (crédito normal sin forma de cobro específica) — todas las
/// obligatoriedades documentadas son condicionales a concepto tipo "Pago"
/// o forma de cobro bancarizada, fuera del caso mínimo v1 salvo que el
/// llamador las pase explícitamente vía `extra`.
///
/// SUPUESTO NO VERIFICADO: `IMPORTE_COBRO` va tal cual, en pesos. Los
/// importes que son `Double` sí se escalan x100, y no se sabe si este, que
/// va como texto, también lo espera: probarlo antes de usarlo.
const CLAVES_LISTA_PARAMETROS: &[&str] = &[
    "ES_COBRO_POR_DEPOSITAR",
    "FORMA_COBRO_ID",
    "REFERENCIA",
    "FECHA_APLICACION",
    "IMPORTE_COBRO",
    "CUENTA_BAN_ID",
    "BANCO_ORIGEN_ID",
    "NUM_CUENTA_ORIGEN",
    "ARCHIVO_CEP",
    "REFER_MOVTO_BA",
    "LUGAR_EXPEDICION_ID",
    "USO_CFDI",
    "SUCURSAL_ID",
];

#[async_trait]
impl CxcModule for CxcMicrosip {
    async fn crear_credito(&self, credito: NuevoCredito) -> Result<Credito> {
        // Mapeo modelo-universal → parámetros dll es trabajo síncrono
        // puro (sin tocar la dll), igual que `mapear_nueva_factura` en
        // provider.rs — se hace antes de `spawn_blocking` para devolver
        // errores de validación sin haber tocado la dll.
        let params = mapear_nuevo_credito(&credito)?;

        let dll = self.dll.clone();
        let config = self.config.clone();

        let docto_id: i32 = run_blocking(move || {
            dll.crear_credito(
                &config.db_path,
                &config.usuario,
                &config.password,
                config.metadatos_path.as_deref(),
                params,
            )
        })
        .await?;

        // No existe ningún método `obtener()` previo para créditos que
        // reusar (a diferencia de `FacturasMicrosip::crear`, que reusa
        // `obtener()`) — query mínima nueva contra DOCTOS_CC, confirmada
        // en vivo (`iskandar schema --tabla DOCTOS_CC`): DOCTO_CC_ID
        // (PK, INTEGER) y FOLIO (CHAR(9)) son suficientes para el
        // `Credito{id, folio}` MUY minimal del modelo universal — no
        // hace falta leer ni mapear renglones/importes de vuelta.
        let dll = self.dll.clone();
        let config = self.config.clone();
        run_blocking(move || {
            // docto_id es i32 devuelto por GetDoctoCCId — no es entrada
            // del usuario, seguro interpolarlo en SQL.
            let sql = format!(
                "SELECT DOCTO_CC_ID, FOLIO FROM DOCTOS_CC WHERE DOCTO_CC_ID = {docto_id}"
            );
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(handle, &sql, &[], map_credito_row);
            dll.disconnect(handle).ok();
            resultado?
                .into_iter()
                .next()
                .ok_or_else(|| IskandarError::NotFound(format!("crédito Cxc #{docto_id}")))
        })
        .await
    }
}

fn map_credito_row(row: &RowReader) -> Result<Credito> {
    let docto_id = row.int_field("DOCTO_CC_ID")?;
    Ok(Credito {
        id: EntidadId::Numerico(docto_id as i64),
        folio: row.str_field("FOLIO")?,
    })
}

fn mapear_nuevo_credito(credito: &NuevoCredito) -> Result<CreditoParams> {
    let cliente_id = entidad_id_a_i32("cliente_id", &credito.cliente_id)?;
    // concepto_id es obligatorio en el modelo universal (no Option) — el
    // llamador decide si pasar 0 explícitamente, que Microsip interpreta
    // como el concepto "Cobro" (Refer.md L295-296: "asignar el Id del
    // concepto Cobro").
    let concepto_cc_id = entidad_id_a_i32("concepto_id", &credito.concepto_id)?;

    // Fecha: NuevoCredito.fecha es NaiveDateTime (siempre trae hora,
    // aunque sea medianoche) — a diferencia de NuevaFactura.fecha
    // (NaiveDate). Formato "D/M/A HH:NN" con BARRA confirmado en la doc
    // (Refer.md L297-298: "la hora... es opcional en la captura", pero
    // incluirla siempre es seguro). Si `fecha` es `None`, usamos la
    // fecha/hora local de hoy, igual que `mapear_nueva_factura`.
    let fecha_str = credito
        .fecha
        .unwrap_or_else(|| Local::now().naive_local())
        .format("%d/%m/%Y %H:%M")
        .to_string();

    let folio_str = credito.folio.clone().unwrap_or_else(|| DEFAULT_FOLIO.to_string());
    let descripcion = credito.descripcion.clone().unwrap_or_else(|| DEFAULT_DESCRIPCION.to_string());

    let extra = &credito.extra;
    validar_claves(extra, &[CLAVES_EXTRA, CLAVES_LISTA_PARAMETROS])?;
    let cobrador_id = extra_i32(extra, "CobradorId", DEFAULT_COBRADOR_ID)?;
    // Es dinero ("Importe de descuento por pronto pago", Refer.md L574),
    // misma escala x100 que el resto de los montos — pero -1.0 (default) es
    // el sentinela "automático" y no debe escalarse.
    let dscto_ppag_default = o_automatico(
        "DsctoPpag",
        extra_dec(extra, "DsctoPpag", DEFAULT_DSCTO_PPAG)?,
        cobro_a_dll,
    )?;

    let lista_parametros = lista_de_parametros(extra, CLAVES_LISTA_PARAMETROS)?;

    if credito.aplicaciones.is_empty() {
        return Err(IskandarError::Validation(
            "un crédito necesita al menos una aplicación contra un cargo (mapea a \
             RenglonCreditoCc; AplicaCreditoCc fallaría con un crédito sin renglones)"
                .into(),
        ));
    }

    let aplicaciones = credito
        .aplicaciones
        .iter()
        .map(|aplicacion| mapear_aplicacion(aplicacion, dscto_ppag_default))
        .collect::<Result<Vec<_>>>()?;

    Ok(CreditoParams {
        concepto_cc_id,
        fecha: fecha_str,
        folio: folio_str,
        cliente_id,
        descripcion,
        cobrador_id,
        lista_parametros,
        aplicaciones,
    })
}

fn mapear_aplicacion(
    aplicacion: &iskandar_core::models::AplicacionCargo,
    dscto_ppag: f64,
) -> Result<AplicacionCreditoParams> {
    let cargo_id = match &aplicacion.cargo_id {
        Some(id) => entidad_id_a_i32("aplicaciones[].cargo_id", id)?,
        None => DEFAULT_CARGO_ID,
    };
    let folio_cargo = aplicacion
        .folio_cargo
        .clone()
        .unwrap_or_else(|| DEFAULT_FOLIO_CARGO.to_string());
    if cargo_id == DEFAULT_CARGO_ID && folio_cargo.trim().is_empty() {
        return Err(IskandarError::Validation(
            "aplicaciones[] necesita cargo_id o folio_cargo: a qué cargo se abona".into(),
        ));
    }
    // Es dinero — misma escala x100 que PrecioUnitario en facturas
    // (ver `dinero_a_dll` en provider.rs), no probada en vivo todavía para
    // Cxc específicamente pero consistente con el resto de la Api.
    let importe = cobro_a_dll("aplicaciones[].importe", aplicacion.importe)?;

    Ok(AplicacionCreditoParams {
        cargo_id,
        folio_cargo,
        importe,
        dscto_ppag,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn credito(cargo_id: i64, extra: serde_json::Value) -> NuevoCredito {
        con_aplicacion(json!({"cargo_id": cargo_id, "importe": "19.99"}), extra)
    }

    fn con_aplicacion(aplicacion: serde_json::Value, extra: serde_json::Value) -> NuevoCredito {
        serde_json::from_value(json!({
            "concepto_id": 0,
            "cliente_id": 1042,
            "aplicaciones": [aplicacion],
            "extra": extra,
        }))
        .unwrap()
    }

    fn rechaza(credito: NuevoCredito) -> String {
        match mapear_nuevo_credito(&credito) {
            Err(IskandarError::Validation(m)) => m,
            otro => panic!("debía rechazarse: {:?}", otro.map(|p| p.cliente_id)),
        }
    }

    #[test]
    fn el_dinero_llega_exacto_a_la_dll() {
        let montos = |extra| {
            let p = mapear_nuevo_credito(&credito(7, extra)).unwrap();
            (p.aplicaciones[0].importe, p.aplicaciones[0].dscto_ppag)
        };
        assert_eq!(montos(json!({})), (1999.0, -1.0));
        assert_eq!(montos(json!({"DsctoPpag": 0})), (1999.0, 0.0));
        assert_eq!(montos(json!({"DsctoPpag": 1.13})), (1999.0, 113.0));
    }

    /// -0.01 * 100 = -1.0, que para la DLL es "calcula tú el descuento".
    #[test]
    fn un_importe_negativo_no_se_vuelve_el_automatico() {
        for negativo in ["-0.01", "-5"] {
            let m = rechaza(credito(7, json!({"DsctoPpag": negativo})));
            assert!(m.contains("DsctoPpag") && m.contains(negativo), "{m}");
            let abono = json!({"cargo_id": 7, "importe": negativo});
            let m = rechaza(con_aplicacion(abono, json!({})));
            assert!(m.contains("importe") && m.contains(negativo), "{m}");
        }
    }

    #[test]
    fn no_se_abonan_fracciones_de_centavo() {
        let abono = |importe| con_aplicacion(json!({"cargo_id": 7, "importe": importe}), json!({}));
        assert!(rechaza(abono("19.999")).contains("importe"));
        let p = mapear_nuevo_credito(&abono("19.990")).unwrap();
        assert_eq!(p.aplicaciones[0].importe, 1999.0);

        let m = rechaza(credito(7, json!({"DsctoPpag": 1.135})));
        assert!(m.contains("DsctoPpag") && m.contains("1.135"), "{m}");
        for (dscto, esperado) in [("1.130", 113.0), ("-1", -1.0), ("-1.00", -1.0)] {
            let p = mapear_nuevo_credito(&credito(7, json!({"DsctoPpag": dscto}))).unwrap();
            assert_eq!(p.aplicaciones[0].dscto_ppag, esperado);
        }
    }

    #[test]
    fn un_abono_tiene_que_decir_a_que_cargo_va() {
        for sin_cargo in [
            json!({"importe": 5}),
            json!({"importe": 5, "folio_cargo": " "}),
            json!({"importe": 5, "cargo_id": 0}),
        ] {
            let m = rechaza(con_aplicacion(sin_cargo, json!({})));
            assert!(m.contains("cargo_id") && m.contains("folio_cargo"), "{m}");
        }
        let por_folio = json!({"importe": 5, "folio_cargo": "A123"});
        assert!(mapear_nuevo_credito(&con_aplicacion(por_folio, json!({}))).is_ok());
    }

    /// Con `as i32`, el cobro se aplicaba al cargo 7.
    #[test]
    fn un_id_de_mas_de_32_bits_es_error() {
        const GRANDE: i64 = (1 << 32) + 7;
        assert!(mapear_nuevo_credito(&credito(GRANDE, json!({}))).is_err());
        assert!(mapear_nuevo_credito(&credito(7, json!({"CobradorId": GRANDE}))).is_err());
    }

    #[test]
    fn una_clave_mal_escrita_en_extra_es_error() {
        assert!(mapear_nuevo_credito(&credito(7, json!({"FORMA_COBRO_ID": 3}))).is_ok());
        let e = mapear_nuevo_credito(&credito(7, json!({"FORMA_COBRO": 3})))
            .err()
            .unwrap();
        assert!(e.to_string().contains("FORMA_COBRO_ID"), "{e}");
    }

    /// El manual pide "S" o "N"; `true` llegaba como el texto "true".
    #[test]
    fn un_booleano_en_extra_es_error() {
        let m = rechaza(credito(7, json!({"ES_COBRO_POR_DEPOSITAR": true})));
        assert!(m.contains("ES_COBRO_POR_DEPOSITAR"), "{m}");
    }
}
