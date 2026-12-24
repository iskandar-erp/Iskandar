//! Rutas REST universales sobre los providers activos.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use iskandar_core::models::*;
use iskandar_core::{
    AuditReport, Columna, ERPClient, ERPProvider, EstadoConexion, IskandarError,
};

/// Ajuste que el servidor aplica a cada reporte de auditoría antes de
/// entregarlo (el CLI lo usa para marcar los waivers vigentes).
type AjusteReporte = Box<dyn Fn(&mut AuditReport) + Send + Sync>;

/// Estado compartido del servidor: providers activos por nombre y el token
/// que autoriza las rutas `/api/*`. `/health` queda fuera de la protección.
pub struct ApiState {
    providers: HashMap<String, Arc<dyn ERPProvider>>,
    api_token: String,
    ajuste_reporte: Option<AjusteReporte>,
    /// Providers cuya última auditoría salió sin hallazgos bloqueantes.
    sin_bloqueos: Mutex<HashSet<String>>,
}

impl ApiState {
    pub fn new(providers: HashMap<String, Arc<dyn ERPProvider>>, api_token: String) -> Self {
        Self {
            providers,
            api_token,
            ajuste_reporte: None,
            sin_bloqueos: Mutex::default(),
        }
    }

    pub fn con_ajuste_de_reporte(
        mut self,
        ajuste: impl Fn(&mut AuditReport) + Send + Sync + 'static,
    ) -> Self {
        self.ajuste_reporte = Some(Box::new(ajuste));
        self
    }

    fn client(&self, nombre: &str) -> Result<ERPClient, ApiError> {
        self.providers
            .get(nombre)
            .cloned()
            .map(ERPClient::new)
            .ok_or_else(|| ApiError(IskandarError::UnknownProvider(nombre.to_string())))
    }

    /// Como [`Self::client`], para las rutas que leen o escriben datos del
    /// ERP: con hallazgos bloqueantes no se entrega. Solo audita si nadie lo
    /// ha hecho ya, porque cada auditoría abre conexiones con el ERP.
    async fn client_de_datos(&self, nombre: &str) -> Result<ERPClient, ApiError> {
        let client = self.client(nombre)?;
        let permitido = client.provider().security().is_none()
            || self.sin_bloqueos().contains(nombre)
            || self.auditar(nombre).await?.gate().is_clear();
        if !permitido {
            return Err(IskandarError::SecurityBlocked(nombre.to_string()).into());
        }
        Ok(client)
    }

    /// Corre la auditoría y recuerda si permite usar los datos.
    async fn auditar(&self, nombre: &str) -> Result<AuditReport, ApiError> {
        let client = self.client(nombre)?;
        // Si esta auditoría falla, la anterior ya no respalda nada.
        self.sin_bloqueos().remove(nombre);
        let mut reporte = client
            .security()?
            .security_audit()
            .await
            .map_err(|e| IskandarError::Connection(e.to_string()))?;
        if let Some(ajuste) = &self.ajuste_reporte {
            ajuste(&mut reporte);
        }
        if reporte.gate().is_clear() {
            self.sin_bloqueos().insert(nombre.to_string());
        }
        Ok(reporte)
    }

    fn sin_bloqueos(&self) -> MutexGuard<'_, HashSet<String>> {
        self.sin_bloqueos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn router(state: Arc<ApiState>) -> Router {
    let api_routes = Router::new()
        .route("/api/providers", get(listar_providers))
        .route("/api/{provider}/conexion", get(probar_conexion))
        .route("/api/{provider}/auditoria", get(auditar))
        .route("/api/{provider}/esquema", get(listar_tablas))
        .route("/api/{provider}/esquema/{tabla}", get(describir_tabla))
        .route("/api/{provider}/clientes", get(listar_clientes))
        .route("/api/{provider}/clientes/{id}", get(obtener_cliente))
        .route("/api/{provider}/facturas", post(crear_factura))
        .route("/api/{provider}/facturas/{id}", get(obtener_factura))
        .route("/api/{provider}/inventario/articulos", get(listar_articulos))
        .route("/api/{provider}/cxc/creditos", post(crear_credito))
        // route_layer solo protege las rutas registradas arriba en este
        // Router (no /health, que se agrega después sin el middleware).
        .route_layer(middleware::from_fn_with_state(state.clone(), require_token));

    Router::new()
        .route("/health", get(health))
        .merge(api_routes)
        .with_state(state)
}

/// Exige `Authorization: Bearer <token>` en cada request a `/api/*`.
/// Comparación en tiempo constante para no filtrar el token por timing.
async fn require_token(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));

    match presented {
        Some(token) if constant_time_eq(token.as_bytes(), state.api_token.as_bytes()) => {
            next.run(request).await
        }
        _ => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response(),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

async fn health() -> impl IntoResponse {
    Json(json!({ "status": "ok" }))
}

/// Discovery: qué providers están activos y qué módulos anuncian.
async fn listar_providers(State(state): State<Arc<ApiState>>) -> impl IntoResponse {
    let info: Vec<_> = state
        .providers
        .values()
        .map(|p| {
            json!({
                "name": p.name(),
                "version": p.version(),
                "paises": p.paises(),
                "capacidades": p.capacidades(),
            })
        })
        .collect();
    Json(info)
}

async fn probar_conexion(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
) -> Result<Json<EstadoConexion>, ApiError> {
    let client = state.client(&provider)?;
    Ok(Json(EstadoConexion::probar(client.provider()).await))
}

async fn auditar(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
) -> Result<Json<AuditReport>, ApiError> {
    Ok(Json(state.auditar(&provider).await?))
}

async fn listar_tablas(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
) -> Result<Json<Vec<String>>, ApiError> {
    let client = state.client(&provider)?;
    Ok(Json(client.esquema()?.tablas().await?))
}

async fn describir_tabla(
    State(state): State<Arc<ApiState>>,
    Path((provider, tabla)): Path<(String, String)>,
) -> Result<Json<Vec<Columna>>, ApiError> {
    let client = state.client(&provider)?;
    Ok(Json(client.esquema()?.columnas(&tabla).await?))
}

async fn listar_clientes(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
    Query(filtro): Query<FiltroClientes>,
) -> Result<Json<Vec<Cliente>>, ApiError> {
    let client = state.client_de_datos(&provider).await?;
    Ok(Json(client.clientes()?.listar(filtro).await?))
}

async fn obtener_cliente(
    State(state): State<Arc<ApiState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Result<Json<Cliente>, ApiError> {
    let client = state.client_de_datos(&provider).await?;
    let id = EntidadId::parse(&id);
    Ok(Json(client.clientes()?.obtener(&id).await?))
}

async fn crear_factura(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
    Json(factura): Json<NuevaFactura>,
) -> Result<(StatusCode, Json<Factura>), ApiError> {
    let client = state.client_de_datos(&provider).await?;
    let creada = client.facturas()?.crear(factura).await?;
    Ok((StatusCode::CREATED, Json(creada)))
}

async fn obtener_factura(
    State(state): State<Arc<ApiState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Result<Json<Factura>, ApiError> {
    let client = state.client_de_datos(&provider).await?;
    let id = EntidadId::parse(&id);
    Ok(Json(client.facturas()?.obtener(&id).await?))
}

async fn listar_articulos(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
    Query(filtro): Query<FiltroArticulos>,
) -> Result<Json<Vec<Articulo>>, ApiError> {
    let client = state.client_de_datos(&provider).await?;
    Ok(Json(client.inventario()?.articulos(filtro).await?))
}

async fn crear_credito(
    State(state): State<Arc<ApiState>>,
    Path(provider): Path<String>,
    Json(credito): Json<NuevoCredito>,
) -> Result<(StatusCode, Json<Credito>), ApiError> {
    let client = state.client_de_datos(&provider).await?;
    let creado = client.cxc()?.crear_credito(credito).await?;
    Ok((StatusCode::CREATED, Json(creado)))
}

/// Traducción de errores del framework a HTTP.
struct ApiError(IskandarError);

impl From<IskandarError> for ApiError {
    fn from(e: IskandarError) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            IskandarError::UnknownProvider(_) | IskandarError::NotFound(_) => {
                StatusCode::NOT_FOUND
            }
            IskandarError::UnsupportedModule { .. } | IskandarError::NotImplemented(_) => {
                StatusCode::NOT_IMPLEMENTED
            }
            IskandarError::Validation(_) | IskandarError::Config(_) => StatusCode::BAD_REQUEST,
            IskandarError::SecurityBlocked(_) => StatusCode::FORBIDDEN,
            IskandarError::Connection(_)
            | IskandarError::Provider { .. }
            | IskandarError::Io(_) => StatusCode::BAD_GATEWAY,
        };
        (status, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}
