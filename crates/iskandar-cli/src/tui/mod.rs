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

pub async fn ejecutar(
    api: ClienteApi,
    provider: Option<String>,
    vista: Vista,
    avisos: Vec<String>,
) -> Result<(), Box<dyn Error>> {
    // Antes de tomar la pantalla: un token o URL incorrectos se reportan
    // como cualquier otro error del CLI.
    let mut providers = api.providers().await?;
    providers.sort_by(|a, b| a.name.cmp(&b.name));
    let app = App::new(api.origen().into(), api.sin_cifrar(), providers, provider, vista, avisos)?;

    let mut terminal = ratatui::try_init()?;
    let resultado = ciclo(&mut terminal, api, app).await;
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
            let r = api.clientes(provider, &f, LIMITE, 1).await;
            Respuesta::Clientes(f, r)
        }
        Peticion::Articulos(f) => {
            let r = api.articulos(provider, &f, LIMITE, 1).await;
            Respuesta::Articulos(f, r)
        }
    }
}
