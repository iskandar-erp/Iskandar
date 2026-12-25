//! Pantalla de inicio: si conecta, si es seguro y qué se puede hacer.

use iskandar_core::Capacidades;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::symbols::Marker;
use ratatui::text::Line;
use ratatui::widgets::canvas::{Canvas, Line as Trazo, Points};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph};
use ratatui::Frame;

use super::app::{App, Carga, Vista};
use super::arte::{LEMA, LETRERO, LETRERO_CHICO, LLAMA, LLAMA_CHICA};
use super::dibujo::{alto_envuelto, bloque, texto_desplazable, ACENTO};

/// Naranja de la marca: solo para el logo y el nombre.
const FUEGO: Color = Color::Indexed(208);

/// Espacio mínimo para que los nodos y sus nombres no se encimen.
const ANCHO_RED: u16 = 46;
const ALTO_RED: u16 = 21;
const ANCHO_INFO: u16 = 42;

pub fn inicio(frame: &mut Frame, area: Rect, app: &mut App) {
    let con_red = area.width >= ANCHO_RED + ANCHO_INFO && area.height > ALTO_RED;
    let info = if con_red {
        let [izquierda, derecha] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(area);
        let b = bloque("RED ISKANDAR");
        red(frame, b.inner(izquierda), &app.provider().capacidades);
        frame.render_widget(b, izquierda);

        let b = Block::new()
            .borders(Borders::LEFT)
            .border_style(ACENTO)
            .padding(Padding::horizontal(2));
        let interior = b.inner(derecha);
        frame.render_widget(b, derecha);
        interior
    } else {
        area
    };

    // La portada más grande que quepa sin quitarle espacio a la información.
    let mut lineas = resumen(app, info.width, !con_red);
    let libre = (info.height as usize).saturating_sub(alto_envuelto(&lineas, info.width));
    let portadas: [(&[&str], &[&str]); 4] = [
        (&LLAMA, &LETRERO),
        (&LLAMA_CHICA, &LETRERO_CHICO),
        (&[], &LETRERO_CHICO),
        (&[], &["ISKANDAR"]),
    ];
    let elegida = portadas
        .into_iter()
        .map(|(llama, letrero)| portada(llama, letrero))
        .find(|p| p.len() < libre && p.iter().all(|l| l.width() <= info.width as usize));
    if let Some(mut portada) = elegida {
        portada.push(regla(info.width));
        portada.append(&mut lineas);
        lineas = portada;
    }
    texto_desplazable(frame, info, app, lineas);
}

/// El letrero con el lema debajo y, si se da, la llama a su izquierda.
fn portada(llama: &[&'static str], letrero: &[&'static str]) -> Vec<Line<'static>> {
    let ancho = llama.first().map_or(0, |l| l.chars().count() + 2);
    let textos = letrero.iter().map(|l| l.fg(FUEGO).bold()).chain([LEMA.fg(ACENTO)]);
    textos
        .enumerate()
        .map(|(i, texto)| {
            let llama = llama.get(i).copied().unwrap_or_default();
            Line::from(vec![format!("{llama:<ancho$}").fg(FUEGO), texto])
        })
        .collect()
}

/// Un nodo por módulo. No depende del color: los disponibles llevan `●` y
/// trazo continuo; los que el provider no ofrece, `○` y trazo punteado.
fn red(frame: &mut Frame, area: Rect, c: &Capacidades) {
    let [area, leyenda] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    // Posición respecto al centro: (-1, -1) es arriba a la izquierda.
    let nodos = [
        ("clientes", c.clientes, 0.0, -1.0),
        ("facturas", c.facturas, 0.62, -0.5),
        ("inventario", c.inventario, 1.0, 0.0),
        ("cobranza", c.cxc, 0.62, 0.5),
        ("esquema", c.esquema, 0.0, 1.0),
        ("contabilidad", c.contabilidad, -0.62, 0.5),
        ("compras", c.compras, -1.0, 0.0),
        ("pedidos", c.pedidos, -0.62, -0.5),
    ];
    let radio = (
        f64::from(area.width.min(64)) / 2.0 - 6.0,
        f64::from(area.height.min(29)) / 2.0 - 2.0,
    );
    // Celda central de cada nodo, relativa a `area`: cajas y trazos la
    // comparten para quedar alineados.
    let celda = |x: f64, y: f64| {
        let columna = f64::from(area.width / 2) + (x * radio.0).round();
        let fila = f64::from(area.height.saturating_sub(1) / 2) + (y * radio.1).round();
        (columna.max(0.0) as u16, fila.max(0.0) as u16)
    };
    let centro = celda(0.0, 0.0);

    // Las diagonales van en braille.
    let punto = |(x, y): (u16, u16)| {
        (f64::from(x) + 0.5, f64::from(area.height) - f64::from(y) - 0.5)
    };
    let diagonales = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, f64::from(area.width)])
        .y_bounds([0.0, f64::from(area.height)])
        .paint(|ctx| {
            let (x0, y0) = punto(centro);
            for (_, activo, x, y) in nodos.into_iter().filter(|n| n.2 != 0.0 && n.3 != 0.0) {
                let (x1, y1) = punto(celda(x, y));
                if activo {
                    ctx.draw(&Trazo::new(x0, y0, x1, y1, ACENTO));
                } else {
                    let puntos: Vec<_> = (0..=10)
                        .map(|i| f64::from(i) / 10.0)
                        .map(|t| (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t))
                        .collect();
                    ctx.draw(&Points::new(&puntos, ACENTO));
                }
            }
        });
    frame.render_widget(diagonales, area);

    // Las rectas, con caracteres de línea: se ven continuas.
    for (_, activo, x, y) in nodos.into_iter().filter(|n| n.2 == 0.0 || n.3 == 0.0) {
        let fin = celda(x, y);
        let trazo = match (x == 0.0, activo) {
            (true, true) => "│",
            (true, false) => "┊",
            (false, true) => "─",
            (false, false) => "┈",
        };
        for columna in centro.0.min(fin.0)..=centro.0.max(fin.0) {
            for fila in centro.1.min(fin.1)..=centro.1.max(fin.1) {
                if let Some(c) = frame.buffer_mut().cell_mut((area.x + columna, area.y + fila)) {
                    c.set_symbol(trazo).set_fg(ACENTO);
                }
            }
        }
    }

    for (nombre, activo, x, y) in nodos {
        let punto = if activo { "●" } else { "○" };
        let caja = [
            Line::from("┌╌╌╌┐").fg(ACENTO),
            Line::from(vec!["╎ ".fg(ACENTO), punto.into(), " ╎".fg(ACENTO)]),
            Line::from("└╌╌╌┘").fg(ACENTO),
        ];
        let nombre = if activo { Line::from(nombre) } else { Line::from(nombre).dim() };
        nodo(frame, area, celda(x, y), caja, nombre);
    }
    let caja = [
        Line::from("┌─────┐").fg(ACENTO),
        Line::from(vec!["│  ".fg(ACENTO), "◆".into(), "  │".fg(ACENTO)]),
        Line::from("└─────┘").fg(ACENTO),
    ];
    nodo(frame, area, centro, caja, Line::from("iskandar").fg(ACENTO).bold());

    frame.render_widget(Line::from("● disponible   ○ sin soporte").dim().centered(), leyenda);
}

/// Caja de tres líneas con su nombre debajo; `(x, y)` es su celda central.
fn nodo(frame: &mut Frame, area: Rect, (x, y): (u16, u16), caja: [Line; 3], nombre: Line) {
    let filas = caja.into_iter().chain([nombre]).zip((area.y + y).saturating_sub(1)..);
    for (linea, y) in filas {
        let ancho = linea.width() as u16;
        let r = Rect::new((area.x + x).saturating_sub(ancho / 2), y, ancho, 1).intersection(area);
        frame.render_widget(Clear, r);
        frame.render_widget(Paragraph::new(linea), r);
    }
}

fn regla(ancho: u16) -> Line<'static> {
    Line::from("─".repeat(ancho as usize)).fg(ACENTO).dim()
}

/// `con_modulos`: lista también lo que muestra la red cuando esta no cabe.
fn resumen(app: &App, ancho: u16, con_modulos: bool) -> Vec<Line<'static>> {
    let titulo = |t: &'static str| Line::from(t).fg(ACENTO).bold();
    let provider = app.provider();

    let version = match &app.datos.estado {
        Carga::Lista(e) => format!("  v{}", e.version),
        _ => String::new(),
    };
    let mut l = vec![
        Line::from(vec!["◆ ".fg(ACENTO), provider.name.clone().fg(ACENTO).bold(), version.dim()]),
        regla(ancho),
    ];

    let (estado, error) = match &app.datos.estado {
        Carga::Lista(e) if e.conexion.ok => ("Operativa".fg(ACENTO), None),
        Carga::Lista(e) => ("FALLÓ".red().bold(), e.conexion.error.clone()),
        Carga::Error(e) => ("ERROR".red().bold(), Some(format!("{e} (F3 para reintentar)"))),
        _ => ("Consultando…".dim(), None),
    };
    l.push(Line::from(vec!["[↔] ".fg(ACENTO), "Conexión   ".into(), estado]));
    l.extend(error.map(|e| Line::from(e).red()));
    l.push(regla(ancho));

    let (estado, detalle) = match &app.datos.auditoria {
        _ if !provider.capacidades.security => ("No disponible".dim(), None),
        Carga::Lista(r) => {
            let total = r.findings.len();
            match r.blockers().count() {
                0 => ("Sin bloqueos".fg(ACENTO), Some(format!("  {total} hallazgo(s)").dim())),
                n => (
                    "BLOQUEADA".red().bold(),
                    Some(format!("  {n} de {total} hallazgo(s): presiona 2").into()),
                ),
            }
        }
        Carga::Error(e) => ("ERROR".red().bold(), Some(format!("  {e}").red())),
        _ => ("Auditando…".dim(), None),
    };
    let mut linea = vec!["[✓] ".fg(ACENTO), "Auditoría  ".into(), estado];
    if app.datos.auditoria.lista().is_none_or(|r| !r.gate().is_clear()) {
        linea[0] = "[!] ".fg(Color::Red);
    }
    if !matches!(app.datos.auditoria, Carga::Lista(_) | Carga::Error(_)) {
        linea[0] = "[ ] ".fg(ACENTO);
    }
    linea.extend(detalle);
    l.extend([Line::from(linea), regla(ancho)]);

    let c = &provider.capacidades;
    l.push(titulo("MÓDULOS DISPONIBLES"));
    for (activo, vista, texto) in [
        (c.security, Vista::Auditoria, "Riesgos y cómo resolverlos"),
        (c.esquema, Vista::Esquema, "Tablas y columnas"),
        (c.clientes, Vista::Clientes, "Catálogo y búsqueda"),
        (c.inventario, Vista::Articulos, "Catálogo y precios"),
    ] {
        if activo {
            l.push(Line::from(vec![
                "■ ".fg(ACENTO),
                format!("{:<11}", vista.titulo()).into(),
                texto.fg(ACENTO),
            ]));
        }
    }
    if con_modulos {
        let (si, no): (Vec<_>, Vec<_>) = [
            ("facturas", c.facturas),
            ("pedidos", c.pedidos),
            ("compras", c.compras),
            ("cobranza", c.cxc),
            ("contabilidad", c.contabilidad),
        ]
        .into_iter()
        .partition(|m| m.1);
        let nombres = |v: Vec<(&str, bool)>| v.iter().map(|m| m.0).collect::<Vec<_>>().join(", ");
        if !si.is_empty() {
            l.push(Line::from(vec!["Por API: ".dim(), nombres(si).into()]));
        }
        if !no.is_empty() {
            l.push(Line::from(format!("Sin soporte: {}", nombres(no))).dim());
        }
    }

    // Con `iskandar remoto` el servidor solo existe para esta sesión.
    let url = match app.origen.as_str() {
        "local" => Some(String::new()),
        o if o.starts_with("http") => Some(format!(" --url {o}")),
        _ => None,
    };
    if let Some(url) = url {
        l.extend([
            regla(ancho),
            titulo("SCRIPTS Y AGENTES"),
            Line::from(format!("iskandar test --provider {} --json{url}", provider.name)),
        ]);
    }
    if !app.avisos.is_empty() {
        l.extend([regla(ancho), titulo("PROVIDERS NO DISPONIBLES")]);
        l.extend(app.avisos.iter().map(|a| Line::from(a.clone()).yellow()));
    }
    l
}
