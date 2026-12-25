//! Implementación del trait `ERPProvider` para Microsip.
//!
//! La DLL es síncrona y no thread-safe, así que cada operación corre en
//! `spawn_blocking` y `MicrosipDll` serializa el acceso con su `Mutex`.

use std::sync::Arc;

use async_trait::async_trait;
use iskandar_core::models::*;
use iskandar_core::{
    ClientesModule, Columna, CxcModule, ERPProvider, EsquemaModule, FacturasModule,
    InventarioModule, IskandarError, ProviderConfig, Result, SecurityAudit,
};

use chrono::{Local, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;

use crate::articulos::ArticulosMicrosip;
use crate::clientes::ClientesMicrosip;
use crate::cxc::CxcMicrosip;
use crate::dll::{FacturaParams, MicrosipDll, RenglonParams, RowReader};
use crate::models::MicrosipConfig;
use crate::security::SecurityMicrosip;

const PAISES: &[Pais] = &[
    Pais::Mexico,
    Pais::Guatemala,
    Pais::ElSalvador,
    Pais::Honduras,
    Pais::Nicaragua,
    Pais::CostaRica,
    Pais::Panama,
];

pub struct MicrosipProvider {
    config: MicrosipConfig,
    dll: Arc<MicrosipDll>,
    clientes: ClientesMicrosip,
    facturas: FacturasMicrosip,
    articulos: ArticulosMicrosip,
    cxc: CxcMicrosip,
    security: SecurityMicrosip,
}

impl MicrosipProvider {
    pub fn new(mut config: MicrosipConfig) -> Result<Self> {
        config.aplicar_password_de_entorno()?;
        let dll = Arc::new(MicrosipDll::load(&config.dll_path)?);
        let clientes = ClientesMicrosip { dll: dll.clone(), config: config.clone() };
        let facturas = FacturasMicrosip { dll: dll.clone(), config: config.clone() };
        let articulos = ArticulosMicrosip { dll: dll.clone(), config: config.clone() };
        let cxc = CxcMicrosip { dll: dll.clone(), config: config.clone() };
        let security = SecurityMicrosip { dll: dll.clone(), config: config.clone() };
        Ok(Self { config, dll, clientes, facturas, articulos, cxc, security })
    }

    /// Fábrica para registrarse en el `ProviderRegistry`.
    pub fn from_provider_config(config: &ProviderConfig) -> Result<Arc<dyn ERPProvider>> {
        Ok(Arc::new(Self::new(config.typed::<MicrosipConfig>()?)?))
    }
}

#[async_trait]
impl ERPProvider for MicrosipProvider {
    fn name(&self) -> &'static str {
        "microsip"
    }

    fn version(&self) -> String {
        // TODO: consultar GetVersionApiVentasAsString una vez conectados.
        env!("CARGO_PKG_VERSION").to_string()
    }

    fn paises(&self) -> &[Pais] {
        PAISES
    }

    async fn probar_conexion(&self) -> Result<()> {
        let dll = self.dll.clone();
        let config = self.config.clone();
        run_blocking(move || {
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            if !dll.connected(handle)? {
                dll.disconnect(handle).ok();
                return Err(IskandarError::Connection(
                    "DBConnect retornó éxito pero DBConnected reporta desconectado".into(),
                ));
            }
            dll.disconnect(handle)
        })
        .await
    }

    fn clientes(&self) -> Option<&dyn ClientesModule> {
        Some(&self.clientes)
    }

    fn facturas(&self) -> Option<&dyn FacturasModule> {
        Some(&self.facturas)
    }

    fn inventario(&self) -> Option<&dyn InventarioModule> {
        Some(&self.articulos)
    }

    fn esquema(&self) -> Option<&dyn EsquemaModule> {
        Some(self)
    }

    fn cxc(&self) -> Option<&dyn CxcModule> {
        Some(&self.cxc)
    }

    fn security(&self) -> Option<&dyn SecurityAudit> {
        Some(&self.security)
    }
}

struct FacturasMicrosip {
    dll: Arc<MicrosipDll>,
    config: MicrosipConfig,
}

#[async_trait]
impl FacturasModule for FacturasMicrosip {
    async fn crear(&self, factura: NuevaFactura) -> Result<Factura> {
        // El mapeo modelo-universal → parámetros DLL es trabajo síncrono
        // puro (sin tocar la dll), lo hacemos antes de spawn_blocking para
        // poder devolver errores de validación sin haber tocado la dll.
        let params = mapear_nueva_factura(&factura)?;

        let dll = self.dll.clone();
        let config = self.config.clone();

        // SetReglasVentas(ExistenciasNegativas, PrecioMinimo).
        //
        // OJO — inversión de sentido en `existencias_negativas`:
        // `MicrosipConfig::existencias_negativas` (models.rs) se documentó
        // como "permitir existencias negativas", pero el parámetro nativo
        // `ExistenciasNegativas` de `SetReglasVentas` significa lo
        // contrario: 1 = SÍ aplicar la regla que las prohíbe según las
        // preferencias de la empresa; 0 = ignorar la regla (o sea,
        // "permitir"). Por eso el bool se invierte aquí. `validar_precio_minimo`
        // SÍ coincide 1:1 con el parámetro `PrecioMinimo` (1 = validar).
        let reglas_ventas = (
            if config.existencias_negativas { 0 } else { 1 },
            if config.validar_precio_minimo { 1 } else { 0 },
        );

        let docto_id: i32 = run_blocking(move || {
            dll.crear_factura(
                &config.db_path,
                &config.usuario,
                &config.password,
                config.metadatos_path.as_deref(),
                reglas_ventas,
                params,
            )
        })
        .await?;

        // Reusa el mapeo ya validado en vivo de obtener() para construir
        // el `Factura` de retorno a partir del DOCTO_VE_ID real —
        // GetDoctoVeId ya se llamó dentro de crear_factura ANTES de
        // AplicaFactura (es el único momento válido, ver dll.rs), así que
        // aquí solo hace falta una lectura normal de solo lectura.
        self.obtener(&EntidadId::Numerico(docto_id as i64)).await
    }

    async fn obtener(&self, id: &EntidadId) -> Result<Factura> {
        let dll = self.dll.clone();
        let config = self.config.clone();

        // DOCTO_VE_ID es INTEGER en Firebird. Aceptamos Numerico o Texto parseable.
        let id_num: i64 = match id {
            EntidadId::Numerico(n) => *n,
            EntidadId::Texto(s) => s.parse::<i64>().map_err(|_| {
                IskandarError::Validation(format!(
                    "el id de factura debe ser numérico, recibido: '{s}'"
                ))
            })?,
        };

        run_blocking(move || {
            // id_num es i64 — solo dígitos — seguro interpolarlo en SQL.
            // TIPO_DOCTO = 'F' (Factura) confirmado en vivo con
            // `iskandar schema --tabla DOCTOS_VE --valores TIPO_DOCTO`
            // (valores reales: C, F, P). No filtramos por SUBTIPO_DOCTO
            // porque en esta base solo existe el valor 'N'.
            let sql = format!(
                "SELECT DOCTO_VE_ID, FOLIO, FECHA, CLIENTE_ID, IMPORTE_NETO, \
                        TOTAL_IMPUESTOS, FLETES, OTROS_CARGOS, DSCTO_IMPORTE, \
                        TOTAL_RETENCIONES \
                 FROM DOCTOS_VE \
                 WHERE TIPO_DOCTO = 'F' AND DOCTO_VE_ID = {id_num}"
            );
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(handle, &sql, &[], map_factura_row);
            dll.disconnect(handle).ok();
            resultado?
                .into_iter()
                .next()
                .ok_or_else(|| IskandarError::NotFound(format!("factura #{id_num}")))
        })
        .await
    }
}

/// Escala de los campos monetarios de DOCTOS_VE (NUMERIC almacenado como
/// BIGINT). Verificado en vivo con `schema --muestra`: una factura con
/// IMPORTE_NETO "150000" y TOTAL_IMPUESTOS "24000" — 24000/150000 = 16 %
/// exacto, el IVA mexicano — solo cuadra con escala 2 (1500.00 / 240.00).
const ESCALA_MONTOS: u32 = 2;

fn map_factura_row(row: &RowReader) -> Result<Factura> {
    let docto_id = row.int_field("DOCTO_VE_ID")?;
    let cliente_id = row.int_field("CLIENTE_ID")?;

    let importe_neto = monto_field(row, "IMPORTE_NETO")?;
    let total_impuestos = monto_field(row, "TOTAL_IMPUESTOS")?;
    let fletes = monto_field(row, "FLETES")?;
    let otros_cargos = monto_field(row, "OTROS_CARGOS")?;
    let dscto = monto_field(row, "DSCTO_IMPORTE")?;
    let retenciones = monto_field(row, "TOTAL_RETENCIONES")?;
    let total = importe_neto + total_impuestos + fletes + otros_cargos - dscto - retenciones;

    Ok(Factura {
        id: EntidadId::Numerico(docto_id as i64),
        folio: row.str_field("FOLIO")?,
        fecha: fecha_field(row, "FECHA")?,
        cliente_id: EntidadId::Numerico(cliente_id as i64),
        total: Some(total),
        extra: Default::default(),
    })
}

/// Lee un campo monetario (almacenado sin punto decimal, p. ej. "150000"
/// para $1,500.00) y aplica `ESCALA_MONTOS`.
fn monto_field(row: &RowReader, campo: &str) -> Result<Decimal> {
    let raw = row.str_field(campo)?;
    let entero: i64 = raw.trim().parse().map_err(|_| {
        IskandarError::Validation(format!("valor monetario no numérico en {campo}: {raw:?}"))
    })?;
    Ok(Decimal::new(entero, ESCALA_MONTOS))
}

/// Lee un campo de fecha en el formato "DD/MM/AAAA" que devuelve la DLL
/// (verificado en vivo con `schema --muestra` sobre DOCTOS_VE.FECHA).
fn fecha_field(row: &RowReader, campo: &str) -> Result<NaiveDate> {
    let raw = row.str_field(campo)?;
    NaiveDate::parse_from_str(raw.trim(), "%d/%m/%Y").map_err(|_| {
        IskandarError::Validation(format!(
            "formato de fecha inesperado en {campo}: {raw:?} (se esperaba DD/MM/AAAA)"
        ))
    })
}

// ============================================================================
// Mapeo NuevaFactura (modelo universal) → FacturaParams (dll.rs)
//
// Tabla de decisiones completa (con cita de la doc o "SUPUESTO NO
// VERIFICADO") en Contexto/MEMORIA_AGENTES.md. Resumen de los defaults
// que no vienen de `extra` ni del modelo universal:
// ============================================================================

/// 0 = dirección principal del cliente. Documentado (Refer.md L722-724).
const DEFAULT_DIR_CONSIG_ID: i32 = 0;
/// 0 = almacén principal de la empresa. Documentado (Refer.md L725-727).
const DEFAULT_ALMACEN_ID: i32 = 0;
/// SUPUESTO NO VERIFICADO: la doc no da default para TipoDscto/Descuento;
/// 'P' + 0.0 es un no-op inequívoco (0% de descuento extra). Con
/// TipoDscto='P', Descuento es un PORCENTAJE y no debe pasar por
/// `dinero_a_dll`. TipoDscto='$' (monto fijo) se rechaza: Descuento sería
/// dinero, necesitaría esa escala, y nunca se ha probado en vivo.
const DEFAULT_TIPO_DSCTO: &str = "P";
const DEFAULT_DESCUENTO: Decimal = Decimal::ZERO;
/// Documentado como opcional (Refer.md L740).
const DEFAULT_ORDEN_COMPRA: &str = "";
/// SUPUESTO NO VERIFICADO: la doc no da default; 0.0 es el único valor
/// que no dispara los errores 13/15 ("artículo de fletes/otros cargos no
/// está definido en las preferencias de la empresa"). Son montos de
/// dinero — pasan por `cobro_a_dll` en `mapear_nueva_factura`.
const DEFAULT_FLETES: Decimal = Decimal::ZERO;
const DEFAULT_OTROS_CARGOS: Decimal = Decimal::ZERO;
/// -1 = según las políticas de comisión de vendedores. Documentado
/// (Refer.md L747-748).
const DEFAULT_PCTJE_COMIS: Decimal = Decimal::NEGATIVE_ONE;
/// 0 = condición de pago asociada al cliente. Documentado (Refer.md L761).
/// SUPUESTO NO VERIFICADO: que con ImporteCobro = -1 la factura quede pagada
/// aunque la condición del cliente sea a crédito.
const DEFAULT_COND_PAGO_ID: i32 = 0;
/// 0 = vendedor asociado al cliente. Documentado (Refer.md L744).
const DEFAULT_VENDEDOR_ID: i32 = 0;
/// 0 = sin sustitución de impuesto. Documentado (Refer.md L768). Ambos
/// deben ir en 0, o ambos > 0 — nunca uno solo.
const DEFAULT_IMPTO_SUSTITUIDO_ID: i32 = 0;
const DEFAULT_IMPTO_SUSTITUTO_ID: i32 = 0;
/// Opcional; solo tiene efecto si se registra un importe de cobro
/// (Refer.md L770-771).
const DEFAULT_DESCRIPCION_COBRO: &str = "";
/// -1 = precio/descuento según políticas Microsip — política documentada
/// también a nivel de renglón (Refer.md L989-995) y ya reflejada en el
/// comentario de `Renglon::precio_unitario`/`descuento_pctje` en el core.
const DEFAULT_PRECIO_UNITARIO: f64 = -1.0;
const DEFAULT_PCTJE_DSCTO_RENGLON: f64 = -1.0;

/// Claves de `extra` que son parámetros de `NuevaFactura` o llamadas propias
/// de la DLL. Las demás válidas están en [`CLAVES_LISTA_PARAMETROS`].
const CLAVES_EXTRA: &[&str] = &[
    "DirConsigId",
    "AlmacenId",
    "TipoDscto",
    "Descuento",
    "OrdenCompra",
    "Fletes",
    "OtrosCargos",
    "PctjeComis",
    "CondPagoId",
    "VendedorId",
    "ImptoSustituidoId",
    "ImptoSustitutoId",
    "ImporteCobro",
    "DescripcionCobro",
    "DirClienteId",
    "FormasCobroCbb",
];

/// Claves de `extra` que, si están presentes, forman el objeto
/// `PLHandle` de `NuevaFactura` (Refer.md, sección "Parámetros de la
/// lista"). Si ninguna está presente se pasa `PLHandle = -1` ("no hay
/// lista de parámetros, se toma el default de cada uno" — Refer.md
/// L780-781, confirmado explícitamente para NuevaFactura, no una
/// extrapolación de NuevoPedido).
const CLAVES_LISTA_PARAMETROS: &[&str] = &[
    "USO_CFDI",
    "LUGAR_EXPEDICION_ID",
    "FORMA_COBRO_ID",
    "CENTRO_COSTO_ID",
    "IMPUESTO_INCLUIDO",
];

fn mapear_nueva_factura(factura: &NuevaFactura) -> Result<FacturaParams> {
    let cliente_id = entidad_id_a_i32("cliente_id", &factura.cliente_id)?;

    // Fecha: la doc NO documenta ningún sentinela (p. ej. string vacío)
    // para "fecha del día" en NuevaFactura — a diferencia de otros
    // parámetros que sí llevan la palabra "opcional" explícita. Para no
    // depender de un comportamiento no documentado, cuando `fecha` es
    // `None` calculamos la fecha local de hoy y la formateamos
    // explícitamente, en vez de mandar "".
    let fecha_str = factura
        .fecha
        .unwrap_or_else(|| Local::now().date_naive())
        .format("%d/%m/%Y")
        .to_string();

    // Folio: confirmado en la sección NuevoPedido (mismo formato PAnsiChar,
    // mismos valores permitidos que NuevaFactura, Refer.md L702-719):
    // "" (string vacío) = "se asigna el siguiente folio 'sin serie'".
    let folio_str = factura.folio.clone().unwrap_or_default();

    // `moneda`: NuevaFactura (a diferencia de NuevoPedido, que sí trae
    // MonedaId) NO tiene ningún parámetro de moneda en su firma nativa
    // (ApiMspVentasExt.pas L32-38 vs L20-23) — no hay forma de forzar la
    // moneda de una factura por esta Api: Microsip usa la del cliente.
    if factura.moneda.is_some() {
        return Err(IskandarError::Validation(
            "Microsip factura en la moneda del cliente y su Api no permite elegir otra: \
             quita `moneda`"
                .into(),
        ));
    }

    let descripcion = factura.descripcion.clone().unwrap_or_default();

    let extra = &factura.extra;
    validar_claves(extra, &[CLAVES_EXTRA, CLAVES_LISTA_PARAMETROS])?;

    let dir_consig_id = extra_i32(extra, "DirConsigId", DEFAULT_DIR_CONSIG_ID)?;
    let almacen_id = extra_i32(extra, "AlmacenId", DEFAULT_ALMACEN_ID)?;
    let tipo_dscto = extra_string(extra, "TipoDscto", DEFAULT_TIPO_DSCTO)?;
    if tipo_dscto != DEFAULT_TIPO_DSCTO {
        return Err(IskandarError::Validation(format!(
            "extra.TipoDscto solo admite '{DEFAULT_TIPO_DSCTO}' (porcentaje), recibido: \
             '{tipo_dscto}'"
        )));
    }
    let descuento = pctje_a_dll(
        "Descuento",
        extra_dec(extra, "Descuento", DEFAULT_DESCUENTO)?,
    )?;
    let orden_compra = extra_string(extra, "OrdenCompra", DEFAULT_ORDEN_COMPRA)?;
    // Fletes/OtrosCargos son dinero (el default 0.0 no cambia al escalar).
    let fletes = cobro_a_dll("Fletes", extra_dec(extra, "Fletes", DEFAULT_FLETES)?)?;
    let otros_cargos = cobro_a_dll(
        "OtrosCargos",
        extra_dec(extra, "OtrosCargos", DEFAULT_OTROS_CARGOS)?,
    )?;
    let pctje_comis = o_automatico(
        "PctjeComis",
        extra_dec(extra, "PctjeComis", DEFAULT_PCTJE_COMIS)?,
        pctje_a_dll,
    )?;
    let cond_pago_id = extra_i32(extra, "CondPagoId", DEFAULT_COND_PAGO_ID)?;
    let vendedor_id = extra_i32(extra, "VendedorId", DEFAULT_VENDEDOR_ID)?;
    let impto_sustituido_id = extra_i32(extra, "ImptoSustituidoId", DEFAULT_IMPTO_SUSTITUIDO_ID)?;
    let impto_sustituto_id = extra_i32(extra, "ImptoSustitutoId", DEFAULT_IMPTO_SUSTITUTO_ID)?;
    let descripcion_cobro = extra_string(extra, "DescripcionCobro", DEFAULT_DESCRIPCION_COBRO)?;

    let importe_cobro = importe_cobro(factura.condicion_pago, extra)?;

    let lista_parametros = lista_de_parametros(extra, CLAVES_LISTA_PARAMETROS)?;

    let dir_cliente_id = extra
        .get("DirClienteId")
        .map(|v| json_a_i32("extra.DirClienteId", v))
        .transpose()?;

    let formas_cobro_cbb = match extra.get("FormasCobroCbb") {
        None => Vec::new(),
        Some(serde_json::Value::Array(ids)) => ids
            .iter()
            .map(|v| json_a_i32("extra.FormasCobroCbb", v))
            .collect::<Result<_>>()?,
        Some(_) => {
            return Err(IskandarError::Validation(
                "extra.FormasCobroCbb debe ser una lista".into(),
            ))
        }
    };

    let renglones = factura
        .renglones
        .iter()
        .map(mapear_renglon)
        .collect::<Result<Vec<_>>>()?;
    if renglones.is_empty() {
        return Err(IskandarError::Validation(
            "una factura necesita al menos un renglón (AplicaFactura retorna error \
             2 = 'No se han registrado renglones en la factura' si se manda vacía)"
                .into(),
        ));
    }

    Ok(FacturaParams {
        fecha: fecha_str,
        folio: folio_str,
        cliente_id,
        dir_consig_id,
        almacen_id,
        tipo_dscto,
        descuento,
        orden_compra,
        descripcion,
        fletes,
        otros_cargos,
        pctje_comis,
        cond_pago_id,
        vendedor_id,
        impto_sustituido_id,
        impto_sustituto_id,
        importe_cobro,
        descripcion_cobro,
        lista_parametros,
        dir_cliente_id,
        formas_cobro_cbb,
        renglones,
    })
}

fn mapear_renglon(renglon: &Renglon) -> Result<RenglonParams> {
    let articulo_id = entidad_id_a_i32("articulo_id", &renglon.articulo_id)?;
    if renglon.unidades <= Decimal::ZERO {
        return Err(IskandarError::Validation(format!(
            "unidades debe ser mayor que 0, se recibió: {}",
            renglon.unidades
        )));
    }
    let unidades = dec_to_f64("unidades", renglon.unidades)?;
    let precio_unitario = match renglon.precio_unitario {
        Some(p) => o_automatico("precio_unitario", p, dinero_a_dll)?,
        None => DEFAULT_PRECIO_UNITARIO,
    };
    let pctje_dscto = match renglon.descuento_pctje {
        Some(p) => o_automatico("descuento_pctje", p, pctje_a_dll)?,
        None => DEFAULT_PCTJE_DSCTO_RENGLON,
    };
    Ok(RenglonParams {
        articulo_id,
        unidades,
        precio_unitario,
        pctje_dscto,
        notas: renglon.notas.clone().unwrap_or_default(),
    })
}

pub(crate) fn entidad_id_a_i32(campo: &str, id: &EntidadId) -> Result<i32> {
    match id {
        EntidadId::Numerico(n) => i64_a_i32(campo, *n),
        EntidadId::Texto(s) => Err(IskandarError::Validation(format!(
            "{campo} debe ser numérico en Microsip, recibido: '{s}'"
        ))),
    }
}

/// Los ids de Microsip son de 32 bits. Con `as`, uno más grande se
/// convertiría en el id de otro registro.
fn i64_a_i32(campo: &str, n: i64) -> Result<i32> {
    i32::try_from(n)
        .map_err(|_| IskandarError::Validation(format!("{campo} no existe en Microsip: {n}")))
}

fn json_a_i32(campo: &str, v: &serde_json::Value) -> Result<i32> {
    let n = v
        .as_i64()
        .ok_or_else(|| IskandarError::Validation(format!("{campo} debe ser entero")))?;
    i64_a_i32(campo, n)
}

pub(crate) fn dec_to_f64(campo: &str, valor: Decimal) -> Result<f64> {
    valor
        .to_f64()
        .ok_or_else(|| IskandarError::Validation(format!("no se pudo convertir {campo}={valor} a f64")))
}

/// Escala un monto en pesos al formato que la Api de Microsip espera en
/// sus parámetros `Double` de dinero (`PrecioUnitario`, `Fletes`,
/// `OtrosCargos`, `ImporteCobro`, `RenglonCreditoCc.Importe`, etc.): el
/// mismo entero-por-100 que usa internamente para `NUMERIC(*,2)` en las
/// tablas de documentos (`DOCTOS_VE`/`DOCTOS_CC`, confirmado con
/// `RDB$FIELD_SCALE` vía `describir_tabla`).
///
/// **Verificado en vivo 2026-07-29** contra `TEST_PRUEBAS.FDB` con 3 casos
/// independientes (no es un supuesto): `PrecioUnitario=500.0` con
/// `Unidades=1` se registró como `IMPORTE_NETO=$5.00`; `PrecioUnitario=
/// 50000.0` se registró como `$500.00`; `PrecioUnitario=10000.0` x
/// `Unidades=3` se registró como `$300.00` netos (+16% IVA = total
/// `$348.00`, exacto). Se descartó que fuera un artefacto del artículo de
/// prueba (`ARTICULOS.FACTOR_VENTA=0`, `APLICAR_FACTOR_VENTA='N'`, sin
/// ningún campo de conversión activo). `Refer.md` NO documenta esta escala
/// para ningún parámetro `Double` de dinero — se descubrió empíricamente
/// al investigar el bug de `total` reportado en la sesión 2026-07-17
/// (factura de prueba con total `5.80` en vez de `580.00`).
///
/// NO aplica a parámetros que son PORCENTAJES (`PctjeDscto`, `PctjeComis`):
/// ver [`pctje_a_dll`]. Tampoco a los sentinelas documentados (típicamente
/// `-1.0` = "según políticas de Microsip"): ver [`o_automatico`].
///
/// Se multiplica en `Decimal`: en `f64`, 19.99 * 100 da 1998.9999999999998
/// y no se sabe si la DLL redondea o trunca.
pub(crate) fn dinero_a_dll(campo: &str, pesos: Decimal) -> Result<f64> {
    let escalado = no_negativo(campo, pesos)?
        .checked_mul(Decimal::ONE_HUNDRED)
        .ok_or_else(|| {
            IskandarError::Validation(format!("{campo} es demasiado grande: {pesos}"))
        })?;
    dec_to_f64(campo, escalado)
}

/// Como [`dinero_a_dll`], para lo que se cobra, se abona o se descuenta: una
/// fracción de centavo no se puede pagar. Solo los precios pueden llevar más
/// decimales.
pub(crate) fn cobro_a_dll(campo: &str, pesos: Decimal) -> Result<f64> {
    if pesos.normalize().scale() > 2 {
        return Err(IskandarError::Validation(format!(
            "{campo} admite hasta 2 decimales, se recibió: {pesos}"
        )));
    }
    dinero_a_dll(campo, pesos)
}

/// Un porcentaje va sin escalar.
fn pctje_a_dll(campo: &str, pctje: Decimal) -> Result<f64> {
    dec_to_f64(campo, no_negativo(campo, pctje)?)
}

/// Para los parámetros en los que el manual define -1 como "calcúlalo tú":
/// ese valor pasa tal cual y cualquier otro, por `convertir`.
pub(crate) fn o_automatico(
    campo: &str,
    valor: Decimal,
    convertir: fn(&str, Decimal) -> Result<f64>,
) -> Result<f64> {
    if valor == Decimal::NEGATIVE_ONE {
        return Ok(-1.0);
    }
    convertir(campo, valor)
}

/// Un negativo no solo carece de sentido: al escalarlo puede volverse el
/// sentinela de [`o_automatico`] (-0.01 * 100 = -1.0).
fn no_negativo(campo: &str, valor: Decimal) -> Result<Decimal> {
    if valor < Decimal::ZERO {
        return Err(IskandarError::Validation(format!(
            "{campo} no puede ser negativo, se recibió: {valor}"
        )));
    }
    Ok(valor)
}

pub(crate) fn extra_i32(extra: &Extra, clave: &str, default: i32) -> Result<i32> {
    match extra.get(clave) {
        None => Ok(default),
        Some(v) => json_a_i32(&format!("extra.{clave}"), v),
    }
}

/// Un monto o porcentaje de `extra`: número o texto, igual que los del
/// modelo universal.
pub(crate) fn extra_dec(extra: &Extra, clave: &str, default: Decimal) -> Result<Decimal> {
    match extra.get(clave) {
        None => Ok(default),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| IskandarError::Validation(format!("extra.{clave} debe ser numérico"))),
    }
}

pub(crate) fn extra_string(extra: &Extra, clave: &str, default: &str) -> Result<String> {
    match extra.get(clave) {
        None => Ok(default.to_string()),
        Some(v) => v
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| IskandarError::Validation(format!("extra.{clave} debe ser texto"))),
    }
}

/// ImporteCobro: cuánto se cobra al registrar la factura.
///
/// -1 registra el cobro TOTAL (Refer.md L774); es lo que significa contado.
/// Para crédito NO HAY DEFAULT, deliberadamente: no existe ningún sentinela
/// documentado para "no registrar cobro" en una factura a crédito válida (no
/// PPD), y equivocarse la marcaría como pagada — corrupción de cuentas por
/// cobrar reales. El llamador tiene que decir el importe.
fn importe_cobro(condicion: Option<CondicionPago>, extra: &Extra) -> Result<f64> {
    use CondicionPago::{Contado, Credito};

    let total = Decimal::NEGATIVE_ONE;
    let importe = match extra.get("ImporteCobro") {
        Some(_) => Some(extra_dec(extra, "ImporteCobro", total)?),
        None => None,
    };
    let mensaje = match (condicion, importe) {
        (Some(Contado), Some(i)) if i != total => {
            "una factura de contado registra el cobro total: quita extra.ImporteCobro"
        }
        (Some(Credito), Some(i)) if i == total => {
            "extra.ImporteCobro = -1 registra el cobro total: eso es contado, no crédito"
        }
        (Some(Contado), _) => return Ok(-1.0),
        (_, Some(i)) => return o_automatico("ImporteCobro", i, cobro_a_dll),
        (Some(Credito), None) => {
            "una factura a crédito en Microsip necesita extra.ImporteCobro: cuánto se cobra \
             hoy. Que 0 signifique \"sin cobro\" es un SUPUESTO NO VERIFICADO: pruébalo antes \
             contra una base de PRUEBAS"
        }
        (None, None) => "falta condicion_pago: \"contado\" o \"credito\"",
    };
    Err(IskandarError::Validation(mensaje.into()))
}

/// Rechaza las claves de `extra` que ninguna lista conoce: una mal escrita
/// dejaría el documento sin ese dato y sin ningún aviso.
pub(crate) fn validar_claves(extra: &Extra, conocidas: &[&[&str]]) -> Result<()> {
    let conocidas = conocidas.concat();
    match extra.keys().find(|c| !conocidas.contains(&c.as_str())) {
        None => Ok(()),
        Some(clave) => Err(IskandarError::Validation(format!(
            "Microsip no reconoce extra.{clave}. Claves válidas: {}",
            conocidas.join(", ")
        ))),
    }
}

/// Arma los pares (nombre, valor) del objeto `PLHandle` con las `claves` que
/// estén en `extra`. Todo va como texto porque `PLSetParamValue` espera
/// `PAnsiChar` para TODOS los valores, incluidos los que son IDs
/// (ApiMspBasicaExt.pas L170).
pub(crate) fn lista_de_parametros(extra: &Extra, claves: &[&str]) -> Result<Vec<(String, String)>> {
    use serde_json::Value;

    claves
        .iter()
        .filter_map(|clave| extra.get(*clave).map(|valor| (clave.to_string(), valor)))
        .map(|(clave, valor)| match valor {
            Value::String(s) => Ok((clave, s.clone())),
            Value::Number(_) => Ok((clave, valor.to_string())),
            _ => Err(IskandarError::Validation(format!(
                "extra.{clave} debe ser texto o número. Para sí o no, Microsip usa \"S\" o \"N\""
            ))),
        })
        .collect()
}

#[async_trait]
impl EsquemaModule for MicrosipProvider {
    async fn tablas(&self) -> Result<Vec<String>> {
        self.listar_tablas().await
    }

    async fn columnas(&self, tabla: &str) -> Result<Vec<Columna>> {
        let columnas = self.describir_tabla(tabla).await?;
        // El catálogo de Firebird responde vacío, sin error, si no existe.
        if columnas.is_empty() {
            return Err(IskandarError::NotFound(format!("tabla '{}'", tabla.to_uppercase())));
        }
        Ok(columnas)
    }
}

impl MicrosipProvider {
    /// Lista todas las tablas de usuario de la base de empresa.
    pub async fn listar_tablas(&self) -> Result<Vec<String>> {
        let dll = self.dll.clone();
        let config = self.config.clone();
        run_blocking(move || {
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(
                handle,
                "SELECT TRIM(RDB$RELATION_NAME) AS TABLA \
                 FROM RDB$RELATIONS \
                 WHERE RDB$SYSTEM_FLAG = 0 AND RDB$VIEW_SOURCE IS NULL \
                 ORDER BY RDB$RELATION_NAME",
                &[],
                |row| row.str_field("TABLA"),
            );
            dll.disconnect(handle).ok();
            resultado
        })
        .await
    }

    /// Describe las columnas de una tabla (nombre y tipo Firebird).
    pub async fn describir_tabla(&self, tabla: &str) -> Result<Vec<Columna>> {
        let dll = self.dll.clone();
        let config = self.config.clone();
        let tabla = tabla.to_uppercase();
        run_blocking(move || {
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let resultado = dll.query(
                handle,
                "SELECT TRIM(f.RDB$FIELD_NAME) AS CAMPO, \
                        fs.RDB$FIELD_TYPE AS TIPO_ID, \
                        fs.RDB$FIELD_LENGTH AS LONGITUD, \
                        fs.RDB$FIELD_SCALE AS ESCALA, \
                        fs.RDB$FIELD_SUB_TYPE AS SUBTIPO \
                 FROM RDB$RELATION_FIELDS f \
                 JOIN RDB$FIELDS fs ON f.RDB$FIELD_SOURCE = fs.RDB$FIELD_NAME \
                 WHERE TRIM(f.RDB$RELATION_NAME) = :tabla \
                 ORDER BY f.RDB$FIELD_POSITION",
                &[("tabla", &tabla)],
                |row| {
                    let nombre = row.str_field("CAMPO")?;
                    let tipo_id = row.int_field("TIPO_ID")?;
                    let longitud = row.int_field("LONGITUD").unwrap_or(0);
                    // RDB$FIELD_SCALE es 0 o negativo (p. ej. -2 = 2
                    // decimales); RDB$FIELD_SUB_TYPE 1/2 marca NUMERIC/DECIMAL
                    // sobre un entero base — sin esto no hay forma de saber
                    // la escala real de un campo monetario, solo adivinarla.
                    let escala = row.int_field("ESCALA").unwrap_or(0);
                    let subtipo = row.int_field("SUBTIPO").unwrap_or(0);
                    Ok(Columna {
                        nombre,
                        tipo: tipo_firebird(tipo_id, longitud, subtipo, escala),
                    })
                },
            );
            dll.disconnect(handle).ok();
            resultado
        })
        .await
    }

    /// Lista los valores distintos que existen para `campo` en `tabla`.
    /// Solo para diagnóstico manual (`iskandar schema --tabla T --valores C`);
    /// `tabla` y `campo` deben ser identificadores SQL válidos (no vienen
    /// de la API HTTP, solo del CLI local), así que se validan aquí en vez
    /// de enlazarse como parámetro — Firebird no permite bind params en
    /// nombres de columna/tabla.
    pub async fn valores_distintos(&self, tabla: &str, campo: &str) -> Result<Vec<String>> {
        for ident in [tabla, campo] {
            if ident.is_empty() || !ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(IskandarError::Validation(format!(
                    "identificador SQL inválido: '{ident}'"
                )));
            }
        }
        let dll = self.dll.clone();
        let config = self.config.clone();
        let tabla = tabla.to_uppercase();
        let campo = campo.to_uppercase();
        run_blocking(move || {
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let sql = format!("SELECT DISTINCT TRIM({campo}) AS VALOR FROM {tabla} ORDER BY VALOR");
            let resultado = dll.query(handle, &sql, &[], |row| row.str_field("VALOR"));
            dll.disconnect(handle).ok();
            resultado
        })
        .await
    }

    /// Imprime las primeras `limite` filas de `tabla`, todas las columnas
    /// como texto (vía `DtstGetFieldAsString`, que formatea cualquier tipo
    /// — fechas, decimales, etc. — como lo haría la UI de Microsip).
    /// Solo para diagnóstico manual antes de implementar el mapeo real de
    /// una entidad nueva.
    pub async fn muestra_tabla(&self, tabla: &str, limite: u32) -> Result<Vec<Vec<(String, String)>>> {
        let campos = self.describir_tabla(tabla).await?;
        let nombres: Vec<String> = campos.into_iter().map(|c| c.nombre).collect();
        if nombres.is_empty() {
            return Ok(vec![]);
        }

        let dll = self.dll.clone();
        let config = self.config.clone();
        let tabla = tabla.to_uppercase();
        let cols_sql = nombres.join(", ");
        run_blocking(move || {
            let handle = dll.connect(&config.db_path, &config.usuario, &config.password)?;
            let sql = format!("SELECT FIRST {limite} {cols_sql} FROM {tabla}");
            let resultado = dll.query(handle, &sql, &[], |row| {
                Ok(nombres
                    .iter()
                    .map(|n| {
                        let valor = row.str_field(n).unwrap_or_else(|e| format!("<error: {e}>"));
                        (n.clone(), valor)
                    })
                    .collect())
            });
            dll.disconnect(handle).ok();
            resultado
        })
        .await
    }
}

fn tipo_firebird(id: i32, longitud: i32, subtipo: i32, escala: i32) -> String {
    // Un NUMERIC(p,s)/DECIMAL(p,s) de Firebird se almacena en un entero
    // base (SMALLINT/INTEGER/BIGINT) marcado con RDB$FIELD_SUB_TYPE 1 o 2
    // y RDB$FIELD_SCALE negativo. Sin revisar subtipo/escala, un
    // SMALLINT/INTEGER/BIGINT "crudo" es indistinguible de un monto
    // decimal — la única forma de saber cuántos decimales tiene un campo
    // monetario es leer esto, nunca asumirlo.
    if (subtipo == 1 || subtipo == 2) && escala < 0 {
        let tipo_base = match subtipo {
            1 => "NUMERIC",
            _ => "DECIMAL",
        };
        return format!("{tipo_base}(*,{})", -escala);
    }
    match id {
        14 => format!("CHAR({longitud})"),
        37 => format!("VARCHAR({longitud})"),
        7 => "SMALLINT".to_string(),
        8 => "INTEGER".to_string(),
        16 => "BIGINT".to_string(),
        10 => "FLOAT".to_string(),
        27 => "DOUBLE PRECISION".to_string(),
        12 => "DATE".to_string(),
        13 => "TIME".to_string(),
        35 => "TIMESTAMP".to_string(),
        261 => "BLOB".to_string(),
        _ => format!("TIPO_{id}"),
    }
}

/// Corre trabajo síncrono de la DLL fuera del executor async.
pub(crate) async fn run_blocking<T, F>(f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| IskandarError::Connection(format!("tarea bloqueante falló: {e}")))?
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn extra(v: serde_json::Value) -> Extra {
        v.as_object().unwrap().clone()
    }

    fn factura(extra_: serde_json::Value) -> NuevaFactura {
        NuevaFactura {
            cliente_id: 1042.into(),
            renglones: vec![Renglon {
                articulo_id: 88.into(),
                unidades: 3.into(),
                precio_unitario: Some(Decimal::new(1999, 2)),
                descuento_pctje: None,
                notas: None,
            }],
            fecha: None,
            folio: None,
            moneda: None,
            condicion_pago: None,
            descripcion: None,
            extra: extra(extra_),
        }
    }

    /// No sabemos si la DLL trunca o redondea: $19.99 debe llegar como 1999,
    /// no como 1998.9999999999998.
    #[test]
    fn el_dinero_llega_exacto_a_la_dll() {
        let p = mapear_nueva_factura(&factura(json!({
            "ImporteCobro": 1.13, "Fletes": 19.99, "OtrosCargos": "0.29"
        })))
        .unwrap();
        assert_eq!(p.renglones[0].precio_unitario, 1999.0);
        assert_eq!(
            (p.fletes, p.otros_cargos, p.importe_cobro),
            (1999.0, 29.0, 113.0)
        );

        let automatico = mapear_nueva_factura(&factura(json!({"ImporteCobro": -1}))).unwrap();
        assert_eq!(automatico.importe_cobro, -1.0);
    }

    fn rechaza(f: NuevaFactura) -> String {
        match mapear_nueva_factura(&f) {
            Err(IskandarError::Validation(m)) => m,
            otro => panic!("debía rechazarse: {:?}", otro.map(|p| p.cliente_id)),
        }
    }

    fn con_precio(precio: &str) -> NuevaFactura {
        let mut f = factura(json!({"ImporteCobro": -1}));
        f.renglones[0].precio_unitario = Some(precio.parse().unwrap());
        f
    }

    /// -0.01 * 100 = -1.0, que para la DLL es "cobra el total" o "usa el
    /// precio de tus políticas".
    #[test]
    fn un_importe_negativo_no_se_vuelve_el_automatico() {
        for negativo in ["-0.01", "-1.01", "-100"] {
            let m = rechaza(con_precio(negativo));
            assert!(m.contains("precio_unitario") && m.contains(negativo), "{m}");
            for clave in ["ImporteCobro", "Fletes", "OtrosCargos"] {
                let m = rechaza(factura(json!({"ImporteCobro": -1, clave: negativo})));
                assert!(m.contains(clave) && m.contains(negativo), "{m}");
            }
        }
    }

    #[test]
    fn menos_uno_solo_es_automatico_donde_lo_dice_el_manual() {
        let p = mapear_nueva_factura(&con_precio("-1")).unwrap();
        assert_eq!(p.renglones[0].precio_unitario, -1.0);
        assert_eq!(p.importe_cobro, -1.0);
        for clave in ["Fletes", "OtrosCargos", "Descuento"] {
            let m = rechaza(factura(json!({"ImporteCobro": -1, clave: -1})));
            assert!(m.contains(clave), "{m}");
        }
    }

    #[test]
    fn un_porcentaje_negativo_es_error() {
        let con_descuento = |pctje: i64| {
            let mut f = factura(json!({"ImporteCobro": -1}));
            f.renglones[0].descuento_pctje = Some(pctje.into());
            f
        };
        let p = mapear_nueva_factura(&con_descuento(-1)).unwrap();
        assert_eq!(p.renglones[0].pctje_dscto, -1.0);
        assert!(rechaza(con_descuento(-5)).contains("descuento_pctje"));
        for clave in ["Descuento", "PctjeComis"] {
            let m = rechaza(factura(json!({"ImporteCobro": -1, clave: -5})));
            assert!(m.contains(clave), "{m}");
        }
    }

    #[test]
    fn las_unidades_deben_ser_mayores_que_cero() {
        for unidades in [0, -3] {
            let mut f = factura(json!({"ImporteCobro": -1}));
            f.renglones[0].unidades = unidades.into();
            assert!(rechaza(f).contains("unidades"), "{unidades}");
        }
    }

    /// La regla no alcanza a los precios.
    #[test]
    fn no_se_cobran_fracciones_de_centavo() {
        for clave in ["ImporteCobro", "Fletes", "OtrosCargos"] {
            let m = rechaza(factura(json!({"ImporteCobro": -1, clave: 100.005})));
            assert!(m.contains(clave) && m.contains("100.005"), "{m}");
        }
        let exacto = json!({"ImporteCobro": "100.500", "Fletes": "1.130", "OtrosCargos": 2.5});
        let p = mapear_nueva_factura(&factura(exacto)).unwrap();
        assert_eq!(
            (p.importe_cobro, p.fletes, p.otros_cargos),
            (10050.0, 113.0, 250.0)
        );

        let p = mapear_nueva_factura(&con_precio("0.1234")).unwrap();
        assert_eq!(p.renglones[0].precio_unitario, 12.34);
    }

    /// Con `as i32`, el cliente 2^32 + 7 se facturaba al cliente 7.
    #[test]
    fn un_id_de_mas_de_32_bits_es_error() {
        const GRANDE: i64 = (1 << 32) + 7;
        let contado = json!({"ImporteCobro": -1});
        let mut cliente = factura(contado.clone());
        cliente.cliente_id = GRANDE.into();
        assert!(rechaza(cliente).contains("cliente_id"));

        let mut articulo = factura(contado);
        articulo.renglones[0].articulo_id = GRANDE.into();
        assert!(rechaza(articulo).contains("articulo_id"));

        for clave in ["AlmacenId", "DirClienteId"] {
            let m = rechaza(factura(json!({"ImporteCobro": -1, clave: GRANDE})));
            assert!(m.contains(clave), "{m}");
        }
        let m = rechaza(factura(
            json!({"ImporteCobro": -1, "FormasCobroCbb": [1, GRANDE]}),
        ));
        assert!(m.contains("FormasCobroCbb"), "{m}");
    }

    /// Ignorar un dato es peor que rechazarlo: la factura sale sin él y
    /// nadie se entera, menos aún un agente.
    #[test]
    fn lo_que_microsip_no_puede_cumplir_es_error() {
        let m = rechaza(factura(json!({"ImporteCobro": -1, "USO_CDFI": "G03"})));
        assert!(m.contains("USO_CDFI") && m.contains("USO_CFDI"), "{m}");

        let mut en_dolares = factura(json!({"ImporteCobro": -1}));
        en_dolares.moneda = Some(Moneda::USD);
        assert!(rechaza(en_dolares).contains("moneda"));

        let en_pesos = json!({"ImporteCobro": -1, "TipoDscto": "$", "Descuento": 50});
        assert!(rechaza(factura(en_pesos)).contains("TipoDscto"));

        let nulo = json!({"ImporteCobro": -1, "USO_CFDI": null});
        assert!(rechaza(factura(nulo)).contains("USO_CFDI"));

        // Llegaba a la DLL como el texto "true", que no es "S" ni "N".
        let booleano = json!({"ImporteCobro": -1, "IMPUESTO_INCLUIDO": true});
        let m = rechaza(factura(booleano));
        assert!(
            m.contains("IMPUESTO_INCLUIDO") && m.contains("\"S\""),
            "{m}"
        );
    }

    #[test]
    fn las_claves_conocidas_de_extra_se_aceptan() {
        let p = mapear_nueva_factura(&factura(json!({
            "DirConsigId": 1, "AlmacenId": 2, "TipoDscto": "P", "Descuento": 5,
            "OrdenCompra": "OC-1", "Fletes": 1, "OtrosCargos": 2, "PctjeComis": -1,
            "CondPagoId": 3, "VendedorId": 4, "ImptoSustituidoId": 0, "ImptoSustitutoId": 0,
            "ImporteCobro": -1, "DescripcionCobro": "d", "DirClienteId": 5,
            "FormasCobroCbb": [6], "USO_CFDI": "G03", "LUGAR_EXPEDICION_ID": 7,
            "FORMA_COBRO_ID": 8, "CENTRO_COSTO_ID": 9, "IMPUESTO_INCLUIDO": "S"
        })))
        .unwrap();
        assert_eq!((p.almacen_id, p.dir_cliente_id), (2, Some(5)));
        assert_eq!(p.formas_cobro_cbb, [6]);
        assert_eq!(p.lista_parametros[0], ("USO_CFDI".into(), "G03".into()));
        assert_eq!(
            p.lista_parametros[1],
            ("LUGAR_EXPEDICION_ID".into(), "7".into())
        );
        assert_eq!(p.lista_parametros.len(), 5);
    }

    fn cobro(condicion_pago: Option<CondicionPago>, extra: serde_json::Value) -> Result<f64> {
        mapear_nueva_factura(&NuevaFactura {
            condicion_pago,
            ..factura(extra)
        })
        .map(|p| p.importe_cobro)
    }

    /// El ejemplo del README, tal como llega por la API.
    #[test]
    fn contado_registra_el_cobro_total() {
        let factura = serde_json::from_value(json!({
            "cliente_id": 1042,
            "condicion_pago": "contado",
            "renglones": [{"articulo_id": 88, "unidades": 3}]
        }));
        let p = mapear_nueva_factura(&factura.unwrap()).unwrap();
        assert_eq!(p.importe_cobro, -1.0);
        assert_eq!(p.renglones[0].precio_unitario, DEFAULT_PRECIO_UNITARIO);
    }

    /// El manual no dice qué ImporteCobro significa "sin cobro". Suponerlo
    /// podría dar por pagada una factura a crédito.
    #[test]
    fn credito_exige_decir_cuanto_se_cobra_hoy() {
        let credito = Some(CondicionPago::Credito);
        let e = cobro(credito, json!({})).unwrap_err().to_string();
        assert!(e.contains("extra.ImporteCobro"), "{e}");
        assert_eq!(cobro(credito, json!({"ImporteCobro": 0})).unwrap(), 0.0);
        assert_eq!(
            cobro(credito, json!({"ImporteCobro": 100.5})).unwrap(),
            10050.0
        );
    }

    #[test]
    fn sin_condicion_de_pago_o_con_una_contradictoria_es_error() {
        let e = cobro(None, json!({})).unwrap_err().to_string();
        assert!(e.contains("condicion_pago"), "{e}");
        assert!(cobro(Some(CondicionPago::Contado), json!({"ImporteCobro": 100})).is_err());
        assert!(cobro(Some(CondicionPago::Credito), json!({"ImporteCobro": -1})).is_err());
    }
}
