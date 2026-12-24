//! Cliente de la API de Iskandar, por HTTP o dentro del mismo proceso.
//!
//! Es lo que permite usar Iskandar desde un equipo que no puede cargar el
//! ERP (p. ej. macOS contra un Iskandar que corre en Windows). El modo en
//! proceso llama al mismo router sin abrir ningún puerto, así que la TUI
//! solo conoce una forma de pedir datos.

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, Uri};
use axum::Router;
use iskandar_core::models::{Articulo, Cliente};
use iskandar_core::{AuditReport, Capacidades, Columna, EstadoConexion};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tower::ServiceExt;

/// Variable con el token de la API, la misma que usa `serve`.
pub const ENV_TOKEN: &str = "ISKANDAR_API_TOKEN";

/// Las consultas a la DLL pueden tardar; esto solo evita esperar por siempre.
const ESPERA: Duration = Duration::from_secs(60);

type Resultado<T> = Result<T, String>;

#[derive(Debug, Clone, Deserialize)]
pub struct InfoProvider {
    pub name: String,
    pub capacidades: Capacidades,
}

#[derive(Clone)]
pub struct ClienteApi {
    transporte: Transporte,
    token: String,
}

#[derive(Clone)]
enum Transporte {
    Http { agente: ureq::Agent, base: String, cifrado_o_local: bool },
    EnProceso(Router),
}

impl ClienteApi {
    pub fn http(url: &str, token: String) -> Resultado<Self> {
        let base = url.trim_end_matches('/');
        let uri: Uri = base.parse().map_err(|e| format!("URL inválida '{url}': {e}"))?;
        match uri.scheme_str() {
            Some("http") => {}
            Some("https") => {
                return Err("https todavía no está soportado: usa un túnel SSH y una URL \
                            http://127.0.0.1:<puerto>"
                    .into())
            }
            _ => return Err(format!("la URL debe empezar con http:// (recibido: '{url}')")),
        }
        let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
        let local = host == "localhost"
            || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
        let agente = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(ESPERA))
            // Un proxy del entorno vería el token y los datos del ERP.
            .proxy(None)
            .max_redirects(0)
            .build()
            .new_agent();
        Ok(Self {
            transporte: Transporte::Http { agente, base: base.into(), cifrado_o_local: local },
            token,
        })
    }

    /// `token` debe ser el mismo con el que se construyó el router.
    pub fn en_proceso(router: Router, token: String) -> Self {
        Self { transporte: Transporte::EnProceso(router), token }
    }

    /// De dónde vienen los datos, para mostrarlo.
    pub fn origen(&self) -> &str {
        match &self.transporte {
            Transporte::Http { base, .. } => base,
            Transporte::EnProceso(_) => "local",
        }
    }

    /// El token y los datos viajan sin cifrar por la red.
    pub fn sin_cifrar(&self) -> bool {
        matches!(self.transporte, Transporte::Http { cifrado_o_local: false, .. })
    }

    pub async fn providers(&self) -> Resultado<Vec<InfoProvider>> {
        self.get("/api/providers".into()).await
    }

    pub async fn conexion(&self, provider: &str) -> Resultado<EstadoConexion> {
        self.get(format!("/api/{}/conexion", codificar(provider))).await
    }

    pub async fn auditoria(&self, provider: &str) -> Resultado<AuditReport> {
        self.get(format!("/api/{}/auditoria", codificar(provider))).await
    }

    pub async fn tablas(&self, provider: &str) -> Resultado<Vec<String>> {
        self.get(format!("/api/{}/esquema", codificar(provider))).await
    }

    pub async fn columnas(&self, provider: &str, tabla: &str) -> Resultado<Vec<Columna>> {
        self.get(format!("/api/{}/esquema/{}", codificar(provider), codificar(tabla))).await
    }

    pub async fn clientes(
        &self,
        provider: &str,
        texto: &str,
        limite: u32,
        pagina: u32,
    ) -> Resultado<Vec<Cliente>> {
        let filtro = filtro(texto, limite, pagina);
        self.get(format!("/api/{}/clientes?{filtro}", codificar(provider)))
            .await
    }

    pub async fn articulos(
        &self,
        provider: &str,
        texto: &str,
        limite: u32,
        pagina: u32,
    ) -> Resultado<Vec<Articulo>> {
        let filtro = filtro(texto, limite, pagina);
        self.get(format!(
            "/api/{}/inventario/articulos?{filtro}",
            codificar(provider)
        ))
        .await
    }

    async fn get<T: DeserializeOwned>(&self, ruta: String) -> Resultado<T> {
        let autorizacion = format!("Bearer {}", self.token);
        let (status, cuerpo) = match &self.transporte {
            Transporte::Http { agente, base, .. } => {
                let (agente, url) = (agente.clone(), format!("{base}{ruta}"));
                tokio::task::spawn_blocking(move || {
                    let mut r = agente.get(&url).header("Authorization", &autorizacion).call()?;
                    Ok((r.status().as_u16(), r.body_mut().read_to_string()?))
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e: ureq::Error| format!("no se pudo consultar {base}: {e}"))?
            }
            Transporte::EnProceso(router) => {
                let peticion = Request::get(&ruta)
                    .header(header::AUTHORIZATION, autorizacion)
                    .body(Body::empty())
                    .map_err(|e| e.to_string())?;
                let Ok(r) = router.clone().oneshot(peticion).await;
                let status = r.status().as_u16();
                let bytes = axum::body::to_bytes(r.into_body(), usize::MAX)
                    .await
                    .map_err(|e| e.to_string())?;
                (status, String::from_utf8_lossy(&bytes).into_owned())
            }
        };
        interpretar(status, &cuerpo)
    }
}

fn interpretar<T: DeserializeOwned>(status: u16, cuerpo: &str) -> Resultado<T> {
    #[derive(Deserialize)]
    struct ErrorApi {
        error: String,
    }

    if (200..300).contains(&status) {
        return serde_json::from_str(cuerpo)
            .map_err(|e| format!("respuesta inesperada del servidor: {e}"));
    }
    if status == 401 {
        return Err(format!("el servidor rechazó el token: revisa {ENV_TOKEN}"));
    }
    Err(match serde_json::from_str::<ErrorApi>(cuerpo) {
        Ok(e) => e.error,
        Err(_) if status == 404 => {
            "el servidor no tiene esta función: puede ser una versión anterior de Iskandar".into()
        }
        Err(_) => format!("el servidor respondió HTTP {status}"),
    })
}

fn filtro(texto: &str, limite: u32, pagina: u32) -> String {
    let ventana = format!("limite={limite}&pagina={pagina}");
    match texto.trim() {
        "" => ventana,
        t => format!("{ventana}&texto={}", codificar(t)),
    }
}

/// Codificación porcentual de un segmento de ruta o valor de consulta.
fn codificar(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    use std::sync::Arc;

    use async_trait::async_trait;
    use iskandar_api::ApiState;
    use iskandar_core::models::Pais;
    use iskandar_core::{
        AuditError, ClientesModule, Disposition, ERPProvider, EsquemaModule, InventarioModule,
        SecurityAudit,
    };

    use super::*;
    use crate::demo::Demo;

    fn router(token: &str) -> Router {
        router_de(Arc::new(Demo), token)
    }

    fn router_de(provider: Arc<dyn ERPProvider>, token: &str) -> Router {
        iskandar_api::router(Arc::new(ApiState::new(
            HashMap::from([(provider.name().to_string(), provider)]),
            token.into(),
        )))
    }

    /// Los datos del demo, con una auditoría que se puede bloquear.
    #[derive(Default)]
    struct Vigilado {
        bloqueado: AtomicBool,
        auditorias: AtomicUsize,
    }

    #[async_trait]
    impl ERPProvider for Vigilado {
        fn name(&self) -> &'static str {
            "vigilado"
        }
        fn version(&self) -> String {
            "1".into()
        }
        fn paises(&self) -> &[Pais] {
            &[]
        }
        fn clientes(&self) -> Option<&dyn ClientesModule> {
            Some(&Demo)
        }
        fn inventario(&self) -> Option<&dyn InventarioModule> {
            Some(&Demo)
        }
        fn esquema(&self) -> Option<&dyn EsquemaModule> {
            Some(&Demo)
        }
        fn security(&self) -> Option<&dyn SecurityAudit> {
            Some(self)
        }
    }

    #[async_trait]
    impl SecurityAudit for Vigilado {
        async fn security_audit(&self) -> Result<AuditReport, AuditError> {
            self.auditorias.fetch_add(1, Relaxed);
            let mut reporte = Demo.security_audit().await?;
            if self.bloqueado.load(Relaxed) {
                reporte.findings[0].disposition = Disposition::Blocking;
            }
            Ok(reporte)
        }
    }

    /// La regla vive en el servidor: ningún consumidor puede olvidarla.
    #[tokio::test]
    async fn con_hallazgos_bloqueantes_no_se_entregan_datos() {
        let p = Arc::new(Vigilado::default());
        let api = ClienteApi::en_proceso(router_de(p.clone(), "t"), "t".into());
        let clientes = || api.clientes("vigilado", "", 5, 1);
        let articulos = || api.articulos("vigilado", "", 5, 1);

        p.bloqueado.store(true, Relaxed);
        assert!(clientes().await.unwrap_err().contains("bloqueantes"));
        assert!(articulos().await.unwrap_err().contains("bloqueantes"));
        // El diagnóstico sigue disponible: es lo que permite resolverlo.
        assert!(api.tablas("vigilado").await.is_ok());
        assert!(!api.auditoria("vigilado").await.unwrap().gate().is_clear());

        // Resuelto, se vuelve a permitir, sin auditar en cada consulta.
        p.bloqueado.store(false, Relaxed);
        assert!(clientes().await.is_ok());
        let auditorias = p.auditorias.load(Relaxed);
        assert!(clientes().await.is_ok() && articulos().await.is_ok());
        assert_eq!(p.auditorias.load(Relaxed), auditorias);

        // Una auditoría posterior con bloqueantes cierra el acceso.
        p.bloqueado.store(true, Relaxed);
        api.auditoria("vigilado").await.unwrap();
        assert!(clientes().await.is_err());
    }

    async fn servidor(token: &str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = router(token);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    /// Todas las rutas que usa la TUI, contra el transporte que se le dé.
    async fn recorrer(api: ClienteApi) {
        let p = &api.providers().await.unwrap()[0];
        assert_eq!(p.name, "demo");
        assert!(p.capacidades.esquema);
        assert!(api.conexion("demo").await.unwrap().conexion.ok);
        assert!(api.auditoria("demo").await.unwrap().gate().is_clear());
        assert!(api.tablas("demo").await.unwrap().contains(&"CLIENTES".to_string()));
        assert!(!api.columnas("demo", "clientes").await.unwrap().is_empty());
        let e = api.columnas("demo", "NO/EXISTE ñ").await.unwrap_err();
        assert!(e.contains("NO/EXISTE"), "{e}");
        let todos = api.clientes("demo", "", 50, 1).await.unwrap().len();
        let ferreteros = api
            .clientes("demo", "ferretería", 50, 1)
            .await
            .unwrap()
            .len();
        assert!(ferreteros > 0 && ferreteros < todos);
        assert_eq!(api.articulos("demo", "", 1, 1).await.unwrap().len(), 1);
        assert!(api.conexion("otro").await.unwrap_err().contains("otro"));
    }

    #[tokio::test]
    async fn mismas_respuestas_por_http_y_en_proceso() {
        recorrer(ClienteApi::en_proceso(router("t"), "t".into())).await;
        recorrer(ClienteApi::http(&(servidor("t").await + "/"), "t".into()).unwrap()).await;
    }

    #[tokio::test]
    async fn las_paginas_no_repiten_ni_omiten() {
        let api = ClienteApi::en_proceso(router("t"), "t".into());
        let mut ids = Vec::new();
        for pagina in 1..10 {
            let clientes = api.clientes("demo", "", 2, pagina).await.unwrap();
            if clientes.is_empty() {
                break;
            }
            ids.extend(clientes.into_iter().filter_map(|c| c.id.como_i64()));
        }
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        assert_eq!(api.articulos("demo", "", 3, 2).await.unwrap().len(), 1);
        assert!(api
            .clientes("demo", "", 2, 0)
            .await
            .unwrap_err()
            .contains("pagina"));
    }

    /// `?pagin=2` devolvía la primera página, como si hubiera funcionado.
    #[tokio::test]
    async fn un_parametro_mal_escrito_es_error() {
        let api = ClienteApi::en_proceso(router("t"), "t".into());
        for ruta in [
            "/api/demo/clientes?pagin=2",
            "/api/demo/inventario/articulos?limit=1",
        ] {
            assert!(
                api.get::<serde_json::Value>(ruta.into()).await.is_err(),
                "{ruta}"
            );
        }
    }

    #[tokio::test]
    async fn token_incorrecto_se_explica() {
        let api = ClienteApi::http(&servidor("bueno").await, "malo".into()).unwrap();
        assert!(api.providers().await.unwrap_err().contains(ENV_TOKEN));
    }

    #[test]
    fn valida_la_url_y_detecta_trafico_sin_cifrar() {
        let sin_cifrar = |u: &str| ClienteApi::http(u, "t".into()).unwrap().sin_cifrar();
        assert!(!sin_cifrar("http://127.0.0.1:8080"));
        assert!(!sin_cifrar("http://localhost:8080"));
        assert!(!sin_cifrar("http://[::1]:8080"));
        assert!(sin_cifrar("http://192.168.1.5:8080"));
        assert!(sin_cifrar("http://localhost.ejemplo.com"));
        assert!(ClienteApi::http("https://x", "t".into()).is_err());
        assert!(ClienteApi::http("192.168.1.5:8080", "t".into()).is_err());
    }
}
