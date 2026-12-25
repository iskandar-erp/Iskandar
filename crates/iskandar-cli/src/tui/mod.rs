//! Interfaz de terminal, solo lectura.
//!
//! - [`app`]: estado y teclas, sin entrada/salida.
//! - [`dibujo`]: pinta el estado, con la portada en [`inicio`].
//! - Aquí: el ciclo que une teclado, consultas y pantalla. Las consultas
//!   corren aparte y su respuesta llega por un canal, así que una consulta
//!   lenta nunca congela la interfaz.

mod app;
mod arte;
mod dibujo;
mod inicio;

use std::error::Error;
use std::time::Duration;

use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use tokio::sync::mpsc;

pub use app::Vista;
use app::{App, Peticion, Respuesta, LIMITE};

use crate::cliente::ClienteApi;

enum Mensaje {
    Terminal(std::io::Result<Event>),
    /// Respuesta con la época en que se pidió (ver [`App::recibir`]).
    Api(u64, Respuesta),
}

/// `origen` reemplaza en pantalla a la dirección de la API.
pub async fn ejecutar(
    api: ClienteApi,
    origen: Option<String>,
    provider: Option<String>,
    vista: Vista,
    avisos: Vec<String>,
) -> Result<(), Box<dyn Error>> {
    // Antes de tomar la pantalla: un token o URL incorrectos se reportan
    // como cualquier otro error del CLI.
    let mut providers = api.providers().await?;
    providers.sort_by(|a, b| a.name.cmp(&b.name));
    let origen = origen.unwrap_or_else(|| api.origen().into());
    let app = App::new(origen, api.sin_cifrar(), providers, provider, vista, avisos)?;

    let mut terminal = ratatui::try_init()?;
    // No todas las terminales entregan limpia la pantalla alterna.
    let resultado = match terminal.backend_mut().clear() {
        Ok(()) => ciclo(&mut terminal, api, app).await,
        Err(e) => Err(e.into()),
    };
    ratatui::restore();
    resultado
}

async fn ciclo(
    terminal: &mut ratatui::DefaultTerminal,
    api: ClienteApi,
    mut app: App,
) -> Result<(), Box<dyn Error>> {
    let (tx, mut rx) = mpsc::channel(64);
    let teclado = tx.clone();
    std::thread::spawn(move || loop {
        let evento = event::read();
        let fallo = evento.is_err();
        if teclado.blocking_send(Mensaje::Terminal(evento)).is_err() || fallo {
            break;
        }
    });

    // Mantiene al día el reloj de la cabecera.
    let mut segundo = tokio::time::interval(Duration::from_secs(1));
    loop {
        for peticion in app.pendientes() {
            let (api, tx) = (api.clone(), tx.clone());
            let (provider, epoca) = (app.provider().name.clone(), app.epoca());
            tokio::spawn(async move {
                let respuesta = consultar(&api, &provider, peticion).await;
                // Solo falla si la TUI ya cerró.
                let _ = tx.send(Mensaje::Api(epoca, respuesta)).await;
            });
        }
        terminal.draw(|frame| dibujo::dibujar(frame, &mut app))?;

        let mensaje = tokio::select! {
            m = rx.recv() => m,
            _ = segundo.tick() => continue,
        };
        match mensaje {
            Some(Mensaje::Terminal(evento)) => {
                // Windows reporta también la tecla al soltarla.
                if let Event::Key(tecla) = evento? {
                    if tecla.kind != KeyEventKind::Release {
                        app.tecla(tecla);
                    }
                }
            }
            Some(Mensaje::Api(epoca, respuesta)) => app.recibir(epoca, respuesta),
            None => return Ok(()),
        }
        if app.salir {
            return Ok(());
        }
    }
}

async fn consultar(api: &ClienteApi, provider: &str, peticion: Peticion) -> Respuesta {
    match peticion {
        Peticion::Estado => Respuesta::Estado(api.conexion(provider).await),
        Peticion::Auditoria => Respuesta::Auditoria(api.auditoria(provider).await),
        Peticion::Tablas => Respuesta::Tablas(api.tablas(provider).await),
        Peticion::Columnas(t) => {
            let r = api.columnas(provider, &t).await;
            Respuesta::Columnas(t, r)
        }
        Peticion::Clientes(f) => {
            let r = api.clientes(provider, &f, LIMITE).await;
            Respuesta::Clientes(f, r)
        }
        Peticion::Articulos(f) => {
            let r = api.articulos(provider, &f, LIMITE).await;
            Respuesta::Articulos(f, r)
        }
    }
}
