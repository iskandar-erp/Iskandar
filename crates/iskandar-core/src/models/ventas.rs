//! Documentos de venta: facturas y pedidos.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::common::{EntidadId, Extra, Moneda, Renglon};

/// Si la factura queda cobrada al registrarla o con saldo por cobrar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CondicionPago {
    Contado,
    Credito,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NuevaFactura {
    pub cliente_id: EntidadId,
    /// `None` = sin indicar. El provider que no pueda deducirla debe
    /// rechazar la factura: suponerla corrompe las cuentas por cobrar.
    pub condicion_pago: Option<CondicionPago>,
    /// `None` = fecha del día según el ERP.
    pub fecha: Option<NaiveDate>,
    /// `None` = folio automático (serie por defecto del ERP).
    pub folio: Option<String>,
    pub renglones: Vec<Renglon>,
    pub moneda: Option<Moneda>,
    pub descripcion: Option<String>,
    /// Parámetros específicos del provider, p. ej. `USO_CFDI` o
    /// `LUGAR_EXPEDICION_ID` en México.
    #[serde(default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Factura {
    pub id: EntidadId,
    pub folio: String,
    pub fecha: NaiveDate,
    pub cliente_id: EntidadId,
    pub total: Option<Decimal>,
    #[serde(default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NuevoPedido {
    pub cliente_id: EntidadId,
    pub fecha: Option<NaiveDate>,
    pub folio: Option<String>,
    pub fecha_entrega: Option<NaiveDate>,
    pub renglones: Vec<Renglon>,
    pub descripcion: Option<String>,
    #[serde(default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pedido {
    pub id: EntidadId,
    pub folio: String,
    pub fecha: NaiveDate,
    pub cliente_id: EntidadId,
    #[serde(default)]
    pub extra: Extra,
}
