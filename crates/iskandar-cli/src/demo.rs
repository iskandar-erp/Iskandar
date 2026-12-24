//! Provider `demo`: datos inventados en memoria, para desarrollar y probar
//! Iskandar en cualquier plataforma, sin ERP ni base de datos.

use async_trait::async_trait;
use iskandar_core::models::*;
use iskandar_core::{
    AuditError, AuditReport, ClientesModule, Columna, Disposition, ERPProvider, EsquemaModule,
    Finding, FindingId, InventarioModule, IskandarError, Remediation, Result, Reverify,
    SecurityAudit, Severity,
};
use rust_decimal::Decimal;

pub struct Demo;

const CLIENTES: &[(&str, &str)] = &[
    ("Abarrotes La Esperanza", "XAXX010101000"),
    ("Ferretería El Tornillo", "XAXX010101000"),
    ("Ferretería Peña e Hijos", "XAXX010101000"),
    ("Papelería Núñez", "XAXX010101000"),
    ("Refaccionaria del Norte", "XAXX010101000"),
];

/// Nombre y precio de lista en centavos.
const ARTICULOS: &[(&str, i64)] = &[
    ("Cable calibre 12 (metro)", 1850),
    ("Cinta aislante", 3500),
    ("Foco LED 9 W", 4200),
    ("Martillo de uña 16 oz", 18900),
];

const TABLAS: &[(&str, &[(&str, &str)])] = &[
    ("ARTICULOS", &[("ARTICULO_ID", "INTEGER"), ("NOMBRE", "VARCHAR(200)"), ("ESTATUS", "CHAR(1)")]),
    ("CLIENTES", &[("CLIENTE_ID", "INTEGER"), ("NOMBRE", "VARCHAR(200)")]),
    ("DOCTOS_VE", &[("DOCTO_VE_ID", "INTEGER"), ("FOLIO", "CHAR(9)"), ("IMPORTE_NETO", "NUMERIC(*,2)")]),
];

#[async_trait]
impl ERPProvider for Demo {
    fn name(&self) -> &'static str {
        "demo"
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }
    fn paises(&self) -> &[Pais] {
        &[Pais::Mexico]
    }
    async fn probar_conexion(&self) -> Result<()> {
        Ok(())
    }
    fn clientes(&self) -> Option<&dyn ClientesModule> {
        Some(self)
    }
    fn inventario(&self) -> Option<&dyn InventarioModule> {
        Some(self)
    }
    fn security(&self) -> Option<&dyn SecurityAudit> {
        Some(self)
    }
    fn esquema(&self) -> Option<&dyn EsquemaModule> {
        Some(self)
    }
}

fn filtrar<T>(
    todos: impl Iterator<Item = T>,
    nombre: impl Fn(&T) -> &str,
    texto: Option<String>,
    (limite, saltar): (u32, u64),
) -> Vec<T> {
    let texto = texto.unwrap_or_default().to_lowercase();
    todos
        .filter(|x| nombre(x).to_lowercase().contains(&texto))
        .skip(usize::try_from(saltar).unwrap_or(usize::MAX))
        .take(limite as usize)
        .collect()
}

#[async_trait]
impl ClientesModule for Demo {
    async fn listar(&self, filtro: FiltroClientes) -> Result<Vec<Cliente>> {
        let todos = CLIENTES.iter().zip(1..).map(|((nombre, rfc), id)| Cliente {
            id: EntidadId::Numerico(id),
            nombre: nombre.to_string(),
            id_fiscal: Some(IdFiscal { pais: Pais::Mexico, valor: rfc.to_string() }),
            email: Some(format!("cliente{id}@example.com")),
            telefono: None,
            moneda: Some(Moneda::MXN),
            extra: Default::default(),
        });
        let ventana = ventana(filtro.limite, filtro.pagina)?;
        Ok(filtrar(todos, |c| &c.nombre, filtro.texto, ventana))
    }

    async fn obtener(&self, id: &EntidadId) -> Result<Cliente> {
        self.listar(FiltroClientes::default())
            .await?
            .into_iter()
            .find(|c| &c.id == id)
            .ok_or_else(|| IskandarError::NotFound(format!("cliente #{id}")))
    }

    async fn crear(&self, _cliente: NuevoCliente) -> Result<Cliente> {
        Err(IskandarError::NotImplemented("demo::clientes::crear"))
    }
}

#[async_trait]
impl InventarioModule for Demo {
    async fn articulos(&self, filtro: FiltroArticulos) -> Result<Vec<Articulo>> {
        let todos = ARTICULOS.iter().zip(1..).map(|((nombre, centavos), id)| Articulo {
            id: EntidadId::Numerico(id),
            nombre: nombre.to_string(),
            clave: None,
            precio_lista: Some(Decimal::new(*centavos, 2)),
            existencia: None,
            extra: Default::default(),
        });
        let ventana = ventana(filtro.limite, filtro.pagina)?;
        Ok(filtrar(todos, |a| &a.nombre, filtro.texto, ventana))
    }

    async fn entrada(&self, _entrada: NuevaEntrada) -> Result<DocumentoInventario> {
        Err(IskandarError::NotImplemented("demo::inventario::entrada"))
    }

    async fn salida(&self, _salida: NuevaSalida) -> Result<DocumentoInventario> {
        Err(IskandarError::NotImplemented("demo::inventario::salida"))
    }
}

#[async_trait]
impl EsquemaModule for Demo {
    async fn tablas(&self) -> Result<Vec<String>> {
        Ok(TABLAS.iter().map(|(t, _)| t.to_string()).collect())
    }

    async fn columnas(&self, tabla: &str) -> Result<Vec<Columna>> {
        TABLAS
            .iter()
            .find(|(t, _)| t.eq_ignore_ascii_case(tabla))
            .map(|(_, columnas)| {
                columnas
                    .iter()
                    .map(|(n, t)| Columna { nombre: n.to_string(), tipo: t.to_string() })
                    .collect()
            })
            .ok_or_else(|| IskandarError::NotFound(format!("tabla '{}'", tabla.to_uppercase())))
    }
}

#[async_trait]
impl SecurityAudit for Demo {
    async fn security_audit(&self) -> std::result::Result<AuditReport, AuditError> {
        Ok(AuditReport {
            provider: "demo".into(),
            findings: vec![Finding {
                id: FindingId::new("F-DEMO-EJEMPLO"),
                title: "Hallazgo de ejemplo".into(),
                detail: "El provider demo no se conecta a nada: este hallazgo solo muestra \
                         cómo se ve un reporte."
                    .into(),
                severity: Severity::Low,
                disposition: Disposition::Informational,
                remediation: Remediation {
                    summary: "Configurar un provider real".into(),
                    steps: vec![
                        "Agregar la sección de tu ERP en iskandar.toml.".into(),
                        "Volver a correr la auditoría.".into(),
                    ],
                    reverify: Reverify::ReRunCheck,
                },
                evidence: None,
                waived: None,
            }],
        })
    }
}
