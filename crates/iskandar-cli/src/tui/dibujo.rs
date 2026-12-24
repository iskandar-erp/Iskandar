//! Dibuja el estado de la TUI. Usa los colores de la terminal (no RGB) y
//! nunca depende solo del color para distinguir algo.

use iskandar_core::{Finding, Severity};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::Frame;

use super::app::{Acceso, App, Carga, Vista, LIMITE};

pub fn dibujar(frame: &mut Frame, app: &mut App) {
    let [cabecera, pestanas, cuerpo, pie] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    frame.render_widget(linea_cabecera(app), cabecera);
    let titulos = Vista::TODAS.iter().zip(1..).map(|(v, i)| format!("{i} {}", v.titulo()));
    frame.render_widget(
        Tabs::new(titulos)
            .select(app.vista as usize)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        pestanas,
    );

    if !app.disponible() {
        mensaje(frame, cuerpo, app.vista.titulo(), "Este provider no ofrece esta información.");
    } else {
        match app.vista {
            Vista::Estado => estado(frame, cuerpo, app),
            Vista::Auditoria => auditoria(frame, cuerpo, app),
            Vista::Esquema => esquema(frame, cuerpo, app),
            Vista::Clientes | Vista::Articulos => datos(frame, cuerpo, app),
        }
    }
    frame.render_widget(linea_pie(app), pie);
}

fn linea_cabecera(app: &App) -> Line<'static> {
    let mut spans = vec![
        " Iskandar ".bold(),
        format!("· {} · {}", app.provider().name, app.origen).into(),
    ];
    if app.sin_cifrar {
        spans.push(" · conexión sin cifrar".yellow());
    }
    Line::from(spans)
}

fn linea_pie(app: &App) -> Line<'static> {
    if let Some(texto) = &app.edicion {
        return Line::from(vec![
            " Filtrar: ".bold(),
            texto.clone().into(),
            "█".into(),
            "  Enter aplicar · Esc cancelar".dim(),
        ]);
    }
    let mut ayuda = vec!["q salir", "Tab vista", "r recargar"];
    match app.vista {
        Vista::Estado => {}
        Vista::Auditoria => ayuda.extend(["↑↓ hallazgo", "J/K detalle"]),
        Vista::Esquema => ayuda.extend(["↑↓ tabla", "Enter abrir", "J/K columnas", "/ filtrar"]),
        Vista::Clientes | Vista::Articulos => ayuda.extend(["↑↓ mover", "/ filtrar"]),
    }
    if !app.filtro().is_empty() {
        ayuda.push("Esc quitar filtro");
    }
    if app.hay_varios_providers() {
        ayuda.push("p provider");
    }
    Line::from(format!(" {}", ayuda.join(" · "))).dim()
}

fn mensaje(frame: &mut Frame, area: Rect, titulo: &str, texto: &str) {
    frame.render_widget(
        Paragraph::new(texto).wrap(Wrap { trim: true }).block(Block::bordered().title(titulo)),
        area,
    );
}

/// Dibuja "cargando" o el error; devuelve `true` si no había datos.
fn sin_datos<T>(frame: &mut Frame, area: Rect, titulo: &str, carga: &Carga<T>) -> bool {
    match carga {
        Carga::Lista(_) => return false,
        Carga::Error(e) => {
            mensaje(frame, area, titulo, &format!("Error: {e}\n\nPresiona r para reintentar."))
        }
        Carga::Pendiente | Carga::Cargando => mensaje(frame, area, titulo, "Cargando…"),
    }
    true
}

fn estado(frame: &mut Frame, area: Rect, app: &App) {
    if sin_datos(frame, area, "Estado", &app.datos.estado) {
        return;
    }
    let Some(e) = app.datos.estado.lista() else { return };
    let conexion = match (&e.conexion.ok, &e.conexion.error) {
        (true, _) => "OK".green().bold(),
        (false, error) => {
            format!("FALLÓ: {}", error.as_deref().unwrap_or("sin detalle")).red().bold()
        }
    };
    let c = &e.capacidades;
    let mut lineas = vec![
        Line::from(vec!["Provider   ".dim(), format!("{} v{}", e.provider, e.version).into()]),
        Line::from(vec!["Conexión   ".dim(), conexion]),
        Line::default(),
        Line::from("Módulos".bold()),
    ];
    for (nombre, activo) in [
        ("clientes", c.clientes),
        ("facturas", c.facturas),
        ("pedidos", c.pedidos),
        ("inventario", c.inventario),
        ("compras", c.compras),
        ("cuentas por cobrar", c.cxc),
        ("contabilidad", c.contabilidad),
        ("auditoría de seguridad", c.security),
        ("esquema", c.esquema),
    ] {
        lineas.push(match activo {
            true => Line::from(format!("  [x] {nombre}")),
            false => Line::from(format!("  [ ] {nombre}")).dim(),
        });
    }
    if !app.avisos.is_empty() {
        lineas.extend([Line::default(), Line::from("Providers no disponibles".bold())]);
        lineas.extend(app.avisos.iter().map(|a| Line::from(format!("  {a}")).yellow()));
    }
    frame.render_widget(
        Paragraph::new(lineas).wrap(Wrap { trim: false }).block(Block::bordered().title("Estado")),
        area,
    );
}

fn auditoria(frame: &mut Frame, area: Rect, app: &mut App) {
    if sin_datos(frame, area, "Auditoría", &app.datos.auditoria) {
        return;
    }
    let hallazgos = app.hallazgos();
    let bloqueantes = hallazgos.iter().filter(|f| f.is_blocking()).count();
    let titulo = match bloqueantes {
        0 => format!("Auditoría: sin bloqueos, {} hallazgo(s)", hallazgos.len()),
        n => format!("Auditoría: BLOQUEADA, {n} de {} hallazgo(s)", hallazgos.len()),
    };
    if hallazgos.is_empty() {
        return mensaje(frame, area, &titulo, "Sin hallazgos.");
    }

    let filas: Vec<Row> = hallazgos
        .iter()
        .map(|f| {
            let (texto, color) = severidad(f.severity);
            let marca = if f.is_blocking() { "BLOQUEA" } else { "" };
            Row::new([
                Cell::from(texto).style(Style::new().fg(color)),
                Cell::from(marca).style(Style::new().fg(Color::Red)),
                Cell::from(f.title.clone()),
            ])
        })
        .collect();
    let detalles: Vec<Vec<Line>> = hallazgos.iter().map(|f| detalle(f)).collect();
    let i = app.seleccion().selected().unwrap_or(0);

    let alto = (filas.len() as u16 + 2).min(area.height / 3).max(3);
    let [lista, panel] =
        Layout::vertical([Constraint::Length(alto), Constraint::Min(3)]).areas(area);
    let anchos = [Constraint::Length(8), Constraint::Length(8), Constraint::Min(10)];
    tabla(frame, lista, app, &titulo, None, filas, &anchos);
    let lineas = detalles.into_iter().nth(i).unwrap_or_default();
    panel_desplazable(frame, panel, app, "Detalle", lineas);
}

fn severidad(s: Severity) -> (&'static str, Color) {
    match s {
        Severity::Critical => ("Crítica", Color::Red),
        Severity::High => ("Alta", Color::LightRed),
        Severity::Medium => ("Media", Color::Yellow),
        Severity::Low => ("Baja", Color::Cyan),
        Severity::Info => ("Info", Color::Reset),
    }
}

fn detalle(f: &Finding) -> Vec<Line<'static>> {
    let mut l = vec![
        Line::from(vec![f.title.clone().bold(), format!("  {}", f.id.0).dim()]),
        Line::default(),
        Line::from(f.detail.clone()),
    ];
    if let Some(e) = &f.evidence {
        l.extend([Line::default(), Line::from(vec!["Evidencia: ".bold(), e.clone().into()])]);
    }
    if let Some(w) = &f.waived {
        let texto = format!("{} ({})", w.note, w.granted_at);
        l.extend([Line::default(), Line::from(vec!["Riesgo aceptado: ".bold(), texto.into()])]);
    }
    l.extend([
        Line::default(),
        Line::from(vec!["Cómo resolverlo: ".bold(), f.remediation.summary.clone().into()]),
    ]);
    l.extend(f.remediation.steps.iter().zip(1..).map(|(p, i)| Line::from(format!("  {i}. {p}"))));
    l
}

fn esquema(frame: &mut Frame, area: Rect, app: &mut App) {
    if sin_datos(frame, area, "Esquema", &app.datos.tablas) {
        return;
    }
    let [izquierda, derecha] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(area);

    let visibles = app.tablas_visibles();
    let total = app.datos.tablas.lista().map_or(0, Vec::len);
    let titulo = match visibles.len() {
        n if n == total => format!("Tablas ({total})"),
        n => format!("Tablas ({n} de {total})"),
    };
    let filas: Vec<Row> = visibles.iter().map(|t| Row::new([t.to_string()])).collect();
    tabla(frame, izquierda, app, &titulo, None, filas, &[Constraint::Min(5)]);

    let Some(abierta) = app.datos.abierta.clone() else {
        return mensaje(frame, derecha, "Columnas", "Elige una tabla y presiona Enter.");
    };
    if sin_datos(frame, derecha, &abierta, &app.datos.columnas) {
        return;
    }
    let columnas = app.datos.columnas.lista().map(Vec::as_slice).unwrap_or_default();
    let ancho = columnas.iter().map(|c| c.nombre.chars().count()).max().unwrap_or(0);
    let lineas = columnas
        .iter()
        .map(|c| {
            Line::from(vec![
                Span::raw(format!("{:<ancho$}  ", c.nombre)),
                c.tipo.clone().dim(),
            ])
        })
        .collect::<Vec<_>>();
    let titulo = format!("{abierta} ({} columnas)", columnas.len());
    panel_desplazable(frame, derecha, app, &titulo, lineas);
}

fn datos(frame: &mut Frame, area: Rect, app: &mut App) {
    let titulo = app.vista.titulo();
    match app.acceso() {
        Acceso::Permitido => {}
        Acceso::Bloqueado => {
            return mensaje(
                frame,
                area,
                titulo,
                "La auditoría encontró hallazgos bloqueantes: Iskandar no lee datos del ERP hasta \
                 que se resuelvan. Presiona 2 para ver cómo hacerlo.",
            )
        }
        Acceso::SinAuditoria => {
            sin_datos(frame, area, "Auditoría previa", &app.datos.auditoria);
            return;
        }
    }

    let (filas, encabezado, anchos): (Vec<Row>, _, _) = if app.vista == Vista::Clientes {
        if sin_datos(frame, area, titulo, &app.datos.clientes) {
            return;
        }
        let filas = app.datos.clientes.lista().into_iter().flatten().map(|c| {
            Row::new([
                c.id.to_string(),
                c.nombre.clone(),
                c.id_fiscal.as_ref().map(|f| f.valor.clone()).unwrap_or_default(),
                c.telefono.clone().unwrap_or_default(),
                c.email.clone().unwrap_or_default(),
            ])
        });
        (
            filas.collect(),
            Row::new(["ID", "Nombre", "ID fiscal", "Teléfono", "Correo"]),
            vec![
                Constraint::Length(8),
                Constraint::Fill(3),
                Constraint::Length(14),
                Constraint::Length(14),
                Constraint::Fill(2),
            ],
        )
    } else {
        if sin_datos(frame, area, titulo, &app.datos.articulos) {
            return;
        }
        let filas = app.datos.articulos.lista().into_iter().flatten().map(|a| {
            let numero = |d: &Option<_>| d.map_or("—".into(), |d: rust_decimal::Decimal| d.to_string());
            Row::new([
                Cell::from(a.id.to_string()),
                Cell::from(a.nombre.clone()),
                Cell::from(Line::from(numero(&a.precio_lista)).right_aligned()),
                Cell::from(Line::from(numero(&a.existencia)).right_aligned()),
            ])
        });
        (
            filas.collect(),
            Row::new([
                Cell::from("ID"),
                Cell::from("Nombre"),
                Cell::from(Line::from("Precio lista").right_aligned()),
                Cell::from(Line::from("Existencia").right_aligned()),
            ]),
            vec![
                Constraint::Length(8),
                Constraint::Fill(1),
                Constraint::Length(14),
                Constraint::Length(12),
            ],
        )
    };

    let mut titulo = match filas.len() {
        n if n == LIMITE as usize => format!("{titulo} (primeros {LIMITE}: filtra con /)"),
        n => format!("{titulo} ({n})"),
    };
    if !app.filtro().is_empty() {
        titulo.push_str(&format!(" · filtro: {}", app.filtro()));
    }
    if filas.is_empty() {
        return mensaje(frame, area, &titulo, "Sin resultados.");
    }
    tabla(frame, area, app, &titulo, Some(encabezado.bold()), filas, &anchos);
}

/// Tabla con la selección de la vista actual.
fn tabla(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    titulo: &str,
    encabezado: Option<Row>,
    filas: Vec<Row>,
    anchos: &[Constraint],
) {
    let mut t = Table::new(filas, anchos.iter().copied())
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ")
        .block(Block::bordered().title(titulo.to_string()));
    if let Some(e) = encabezado {
        t = t.header(e);
    }
    frame.render_stateful_widget(t, area, app.seleccion());
}

/// Texto con el desplazamiento de J/K, sin dejar pasar del final.
fn panel_desplazable(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    titulo: &str,
    lineas: Vec<Line<'static>>,
) {
    let ancho = area.width.saturating_sub(2).max(1) as usize;
    // Estimación de líneas ya envueltas; una de más por el corte por palabras.
    let alto: usize = lineas
        .iter()
        .map(|l| match l.width() {
            w if w <= ancho => 1,
            w => w.div_ceil(ancho) + 1,
        })
        .sum();
    let maximo = alto.saturating_sub(area.height.saturating_sub(2) as usize);
    app.desplazamiento = app.desplazamiento.min(u16::try_from(maximo).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lineas)
            .wrap(Wrap { trim: false })
            .scroll((app.desplazamiento, 0))
            .block(Block::bordered().title(titulo.to_string())),
        area,
    );
}

#[cfg(test)]
mod tests {
    use iskandar_core::{Disposition, EsquemaModule};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::super::app::tests::{app, pulsar, reporte};
    use super::super::app::Respuesta;
    use super::*;
    use crate::demo::Demo;

    fn pantalla(app: &mut App, ancho: u16, alto: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(ancho, alto)).unwrap();
        t.draw(|f| dibujar(f, app)).unwrap();
        t.backend().to_string()
    }

    #[tokio::test]
    async fn auditoria_muestra_bloqueo_y_pasos() {
        let mut a = app(Vista::Auditoria);
        assert!(pantalla(&mut a, 80, 24).contains("Cargando"));
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Blocking).await)));
        let p = pantalla(&mut a, 80, 24);
        for t in ["BLOQUEADA", "BLOQUEA", "Hallazgo de ejemplo", "1. Agregar"] {
            assert!(p.contains(t), "falta {t} en:\n{p}");
        }
        a.vista = Vista::Clientes;
        assert!(pantalla(&mut a, 80, 24).contains("no lee datos del ERP"));
    }

    #[tokio::test]
    async fn esquema_muestra_columnas_de_la_tabla_abierta() {
        let mut a = app(Vista::Esquema);
        a.recibir(0, Respuesta::Tablas(Demo.tablas().await.map_err(|e| e.to_string())));
        pulsar(&mut a, "j\n");
        a.recibir(0, Respuesta::Columnas("CLIENTES".into(), Demo.columnas("CLIENTES").await.map_err(|e| e.to_string())));
        let p = pantalla(&mut a, 80, 24);
        assert!(p.contains("CLIENTES (2 columnas)") && p.contains("VARCHAR(200)"), "{p}");
    }

    /// Una terminal diminuta no debe causar un panic en ninguna vista.
    #[tokio::test]
    async fn soporta_terminales_diminutas() {
        for vista in Vista::TODAS {
            let mut a = app(vista);
            a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)));
            a.recibir(0, Respuesta::Tablas(Demo.tablas().await.map_err(|e| e.to_string())));
            for (ancho, alto) in [(1, 1), (5, 3), (20, 6)] {
                pantalla(&mut a, ancho, alto);
            }
        }
    }
}
