//! Dibuja el estado de la TUI. Usa el fondo y el texto de la terminal más un
//! color de acento, y nunca depende solo del color para distinguir algo.

use iskandar_core::models::{Articulo, Cliente, Extra};
use iskandar_core::{Finding, Severity};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::Frame;

use super::app::{Acceso, App, Carga, Vista, LIMITE};
use super::inicio::inicio;

/// Azul legible sobre fondo claro u oscuro.
pub(super) const ACENTO: Color = Color::Indexed(33);
/// Negro de la paleta fija: el `Black` de muchos temas es gris.
const SELECCION: Style = Style::new().fg(Color::Indexed(16)).bg(ACENTO);

/// Desde este tamaño se dibujan el marco y la navegación lateral; en
/// terminales menores ese espacio se deja a los datos.
const MARCO: (u16, u16) = (100, 28);
const NAVEGACION: u16 = 21;

pub fn dibujar(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let cuerpo = if area.width >= MARCO.0 && area.height >= MARCO.1 {
        marco(frame, area, app)
    } else {
        compacto(frame, area, app)
    };

    if !app.disponible() {
        mensaje(frame, cuerpo, app.vista.titulo(), "Este provider no ofrece esta información.");
    } else {
        match app.vista {
            Vista::Inicio => inicio(frame, cuerpo, app),
            Vista::Auditoria => auditoria(frame, cuerpo, app),
            Vista::Esquema => esquema(frame, cuerpo, app),
            Vista::Clientes | Vista::Articulos => datos(frame, cuerpo, app),
        }
    }
    if app.ayuda {
        ayuda(frame, area, app);
    }
}

/// Cabecera, navegación lateral y pie dentro de un marco. Devuelve el área
/// libre para la vista.
fn marco(frame: &mut Frame, area: Rect, app: &App) -> Rect {
    let (derecha, abajo) = (area.right() - 1, area.bottom() - 1);
    let (cabecera, pie, lateral) = (area.y + 2, abajo - 2, area.x + NAVEGACION + 1);

    frame.render_widget(Block::bordered(), area);
    let buf = frame.buffer_mut();
    for y in [cabecera, pie] {
        for x in area.x + 1..derecha {
            buf[(x, y)].set_symbol("─");
        }
    }
    for y in cabecera + 1..pie {
        buf[(lateral, y)].set_symbol("│");
    }
    for (x, y, s) in [
        (area.x, area.y, "┌"),
        (derecha, area.y, "┐"),
        (area.x, abajo, "└"),
        (derecha, abajo, "┘"),
        (area.x, cabecera, "├"),
        (derecha, cabecera, "┤"),
        (area.x, pie, "├"),
        (derecha, pie, "┤"),
        (lateral, cabecera, "┬"),
        (lateral, pie, "┴"),
    ] {
        buf[(x, y)].set_symbol(s).set_fg(ACENTO);
    }

    let linea = |y| Rect::new(area.x + 2, y, area.width - 4, 1);
    let hora = chrono::Local::now().format("%Y-%m-%d  %H:%M:%S").to_string();
    let [izquierda, centro, reloj] = Layout::horizontal([
        Constraint::Length(24),
        Constraint::Fill(1),
        Constraint::Length(24),
    ])
    .areas(linea(area.y + 1));
    let version = concat!("  v", env!("CARGO_PKG_VERSION"));
    frame.render_widget(
        Line::from(vec!["ISKANDAR".fg(ACENTO).bold(), version.into()]),
        izquierda,
    );
    frame.render_widget(origen(app).centered(), centro);
    frame.render_widget(Line::from(hora).fg(ACENTO).right_aligned(), reloj);
    frame.render_widget(linea_pie(app, "   ", area.width - 4), linea(abajo - 1));

    let b = bloque("NAVEGACIÓN");
    let nav = Rect::new(area.x + 1, cabecera + 1, NAVEGACION, pie - cabecera - 1)
        .inner(Margin::new(1, 1));
    let interior = b.inner(nav);
    frame.render_widget(b, nav);
    for (i, v) in Vista::TODAS.iter().enumerate() {
        let fila = Rect { y: interior.y + 1 + 2 * i as u16, height: 1, ..interior };
        let texto = Line::from(format!(" {}  {}", i + 1, v.titulo()));
        let estilo = if i == app.menu { SELECCION } else { Style::new() };
        frame.render_widget(Paragraph::new(texto).style(estilo), fila.intersection(interior));
    }

    Rect::new(lateral + 1, cabecera + 1, derecha - lateral - 1, pie - cabecera - 1)
        .inner(Margin::new(2, 1))
}

/// Para terminales chicas: una línea de cabecera, pestañas y una de ayuda.
fn compacto(frame: &mut Frame, area: Rect, app: &App) -> Rect {
    let [cabecera, pestanas, cuerpo, pie] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let mut titulo = origen(app);
    titulo.spans.insert(0, " ISKANDAR  ".fg(ACENTO).bold());
    frame.render_widget(titulo, cabecera);
    let titulos = Vista::TODAS.iter().zip(1..).map(|(v, i)| format!("{i} {}", v.titulo()));
    frame.render_widget(Tabs::new(titulos).select(app.menu).highlight_style(SELECCION), pestanas);
    frame.render_widget(linea_pie(app, " ", pie.width), pie);
    cuerpo.inner(Margin::new(1, 0))
}

/// A qué sistema se está viendo: visible siempre, para no confundir una base
/// con otra.
fn origen(app: &App) -> Line<'static> {
    let mut spans = vec![format!("{} · {}", app.provider().name, app.origen).fg(ACENTO)];
    if app.sin_cifrar {
        spans.push(" · conexión sin cifrar".yellow());
    }
    Line::from(spans)
}

/// Solo las teclas que hacen algo en la vista actual y que caben enteras; el
/// resto, en F1.
fn linea_pie(app: &App, separador: &'static str, ancho: u16) -> Line<'static> {
    if let Some(texto) = &app.edicion {
        return Line::from(vec![
            " Buscar: ".fg(ACENTO).bold(),
            texto.clone().into(),
            "█".into(),
            "  Enter aplicar · Esc cancelar".dim(),
        ]);
    }
    let mut teclas = vec![("F1", "Ayuda")];
    if app.vista.con_filtro() {
        teclas.push(("F2", "Buscar"));
    }
    teclas.push(("F3", "Refrescar"));
    if matches!(app.vista, Vista::Inicio | Vista::Esquema) {
        teclas.push(("Enter", "Seleccionar"));
    }
    if app.vista.con_ficha() && !app.ficha {
        teclas.push(("Enter", "Detalle"));
    }
    if app.ficha {
        teclas.push(("Esc", "Cerrar detalle"));
    } else if !app.filtro().is_empty() {
        teclas.push(("Esc", "Quitar filtro"));
    } else if app.vista != Vista::Inicio {
        teclas.push(("Esc", "Inicio"));
    }
    teclas.push(("q", "Salir"));
    teclas.push(("↑/↓", "Navegar"));
    if app.hay_varios_providers() {
        teclas.push(("p", "Provider"));
    }
    let mut usado = 0;
    let caben = teclas.into_iter().take_while(|(tecla, texto)| {
        let fin = usado + 2 + Span::raw(*tecla).width() + Span::raw(*texto).width();
        usado = fin + separador.len();
        fin <= ancho as usize
    });
    let spans = caben.flat_map(|(tecla, texto)| {
        [" ".into(), tecla.fg(ACENTO), " ".into(), texto.into(), separador.into()]
    });
    Line::from(spans.collect::<Vec<Span>>())
}

fn ayuda(frame: &mut Frame, area: Rect, app: &App) {
    let mut teclas = vec![
        ("1-5, Tab", "ir a una vista"),
        ("↑ ↓, j k", "moverse por la lista o el menú"),
        ("AvPág RePág", "avanzar o retroceder 10"),
        ("Enter", "abrir la vista, la tabla o el detalle"),
        ("J K", "desplazar el texto o el detalle"),
        ("F2, /", "buscar en Esquema, Clientes y Artículos"),
        ("F3, r", "volver a consultar"),
        ("Esc", "cerrar el detalle, el filtro o la vista"),
        ("q, Ctrl+C", "salir"),
    ];
    if app.hay_varios_providers() {
        teclas.push(("p", "cambiar de provider"));
    }
    let lineas: Vec<Line> = teclas
        .into_iter()
        .map(|(t, d)| Line::from(vec![format!(" {t:<13}").fg(ACENTO), d.into()]))
        .collect();
    let zona = area.centered(Constraint::Length(58), Constraint::Length(lineas.len() as u16 + 2));
    let b = Block::bordered()
        .border_style(ACENTO)
        .title(" AYUDA ")
        .title_bottom(" cualquier tecla para cerrar ");
    frame.render_widget(Clear, zona);
    frame.render_widget(Paragraph::new(lineas).block(b), zona);
}

/// Panel con su título sobre una línea.
pub(super) fn bloque(titulo: &str) -> Block<'static> {
    Block::new()
        .borders(Borders::TOP)
        .border_style(ACENTO)
        .title(Line::from(format!("{titulo} ")).fg(ACENTO).bold())
}

fn mensaje(frame: &mut Frame, area: Rect, titulo: &str, texto: &str) {
    frame.render_widget(
        Paragraph::new(texto).wrap(Wrap { trim: true }).block(bloque(titulo)),
        area,
    );
}

/// Dibuja "cargando" o el error; devuelve `true` si no había datos.
fn sin_datos<T>(frame: &mut Frame, area: Rect, titulo: &str, carga: &Carga<T>) -> bool {
    match carga {
        Carga::Lista(_) => return false,
        Carga::Error(e) => {
            mensaje(frame, area, titulo, &format!("Error: {e}\n\nPresiona F3 para reintentar."))
        }
        Carga::Pendiente | Carga::Cargando => mensaje(frame, area, titulo, "Cargando…"),
    }
    true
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
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
            .spacing(2)
            .areas(area);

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

    let area = ficha(frame, area, app);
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
        // No todos los providers la calculan: sin ningún dato, sobra la columna.
        let con_existencia =
            app.datos.articulos.lista().into_iter().flatten().any(|a| a.existencia.is_some());
        let columnas = if con_existencia { 4 } else { 3 };
        let filas = app.datos.articulos.lista().into_iter().flatten().map(|a| {
            let celdas = [
                Cell::from(a.id.to_string()),
                Cell::from(a.nombre.clone()),
                Cell::from(Line::from(o_guion(&a.precio_lista)).right_aligned()),
                Cell::from(Line::from(o_guion(&a.existencia)).right_aligned()),
            ];
            Row::new(celdas.into_iter().take(columnas))
        });
        (
            filas.collect(),
            Row::new(
                [
                    Cell::from("ID"),
                    Cell::from("Nombre"),
                    Cell::from(Line::from("Precio lista").right_aligned()),
                    Cell::from(Line::from("Existencia").right_aligned()),
                ]
                .into_iter()
                .take(columnas),
            ),
            [
                Constraint::Length(8),
                Constraint::Fill(1),
                Constraint::Length(14),
                Constraint::Length(12),
            ][..columnas]
                .to_vec(),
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

/// Si está abierto, dibuja abajo el detalle de la fila seleccionada, con los
/// valores completos. Devuelve el área que queda para la lista.
fn ficha(frame: &mut Frame, area: Rect, app: &mut App) -> Rect {
    if !app.ficha {
        return area;
    }
    let i = app.seleccion().selected().unwrap_or(0);
    let lineas = if app.vista == Vista::Clientes {
        app.datos.clientes.lista().and_then(|l| l.get(i)).map(ficha_cliente)
    } else {
        app.datos.articulos.lista().and_then(|l| l.get(i)).map(ficha_articulo)
    };
    let Some(lineas) = lineas else { return area };
    let alto = u16::try_from(alto_envuelto(&lineas, area.width) + 1).unwrap_or(u16::MAX);
    let [lista, panel] =
        Layout::vertical([Constraint::Min(4), Constraint::Length(alto.min(area.height * 2 / 3))])
            .spacing(1)
            .areas(area);
    panel_desplazable(frame, panel, app, "Detalle", lineas);
    lista
}

fn ficha_cliente(c: &Cliente) -> Vec<Line<'static>> {
    let campos = [
        ("ID", c.id.to_string()),
        ("ID fiscal", o_guion(&c.id_fiscal.as_ref().map(|f| &f.valor))),
        ("Teléfono", o_guion(&c.telefono)),
        ("Correo", o_guion(&c.email)),
        ("Moneda", o_guion(&c.moneda.as_ref().map(|m| format!("{m:?}")))),
    ];
    campos_de(&c.nombre, campos, &c.extra)
}

fn ficha_articulo(a: &Articulo) -> Vec<Line<'static>> {
    let campos = [
        ("ID", a.id.to_string()),
        ("Clave", o_guion(&a.clave)),
        ("Precio lista", o_guion(&a.precio_lista)),
        ("Existencia", o_guion(&a.existencia)),
    ];
    campos_de(&a.nombre, campos, &a.extra)
}

fn campos_de<const N: usize>(
    nombre: &str,
    campos: [(&str, String); N],
    extra: &Extra,
) -> Vec<Line<'static>> {
    let extra = extra.iter().map(|(k, v)| {
        (k.as_str(), v.as_str().map_or_else(|| v.to_string(), str::to_string))
    });
    let campos = campos.into_iter().chain(extra);
    let campos = campos.map(|(k, v)| Line::from(vec![format!("{k:<14}").dim(), v.into()]));
    std::iter::once(Line::from(nombre.to_string()).bold()).chain(campos).collect()
}

fn o_guion(valor: &Option<impl ToString>) -> String {
    valor.as_ref().map_or_else(|| "—".into(), ToString::to_string)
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
        .row_highlight_style(SELECCION)
        .highlight_symbol("> ")
        .block(bloque(titulo));
    if let Some(e) = encabezado {
        t = t.header(e);
    }
    frame.render_stateful_widget(t, area, app.seleccion());
}

fn panel_desplazable(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    titulo: &str,
    lineas: Vec<Line<'static>>,
) {
    let b = bloque(titulo);
    let interior = b.inner(area);
    frame.render_widget(b, area);
    texto_desplazable(frame, interior, app, lineas);
}

/// Texto con el desplazamiento de J/K, sin dejar pasar del final.
pub(super) fn texto_desplazable(frame: &mut Frame, area: Rect, app: &mut App, lineas: Vec<Line<'static>>) {
    let maximo = alto_envuelto(&lineas, area.width).saturating_sub(area.height as usize);
    app.desplazamiento = app.desplazamiento.min(u16::try_from(maximo).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lineas).wrap(Wrap { trim: false }).scroll((app.desplazamiento, 0)),
        area,
    );
}

/// Estimación de las líneas ya envueltas; una de más por el corte por palabras.
pub(super) fn alto_envuelto(lineas: &[Line], ancho: u16) -> usize {
    let ancho = ancho.max(1) as usize;
    lineas
        .iter()
        .map(|l| match l.width() {
            w if w <= ancho => 1,
            w => w.div_ceil(ancho) + 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use iskandar_core::{
        ClientesModule, Disposition, EsquemaModule, EstadoConexion, InventarioModule,
    };
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::super::app::tests::{app, pulsar, reporte};
    use super::super::app::Respuesta;
    use super::super::arte::{LETRERO, LETRERO_CHICO, LLAMA, LLAMA_CHICA};
    use super::*;
    use crate::demo::Demo;

    fn pantalla(app: &mut App, ancho: u16, alto: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(ancho, alto)).unwrap();
        t.draw(|f| dibujar(f, app)).unwrap();
        t.backend().to_string()
    }

    #[tokio::test]
    async fn inicio_resume_y_se_adapta_al_tamano() {
        let mut a = app(Vista::Inicio);
        assert!(pantalla(&mut a, 120, 45).contains("Consultando"));
        a.recibir(0, Respuesta::Estado(Ok(EstadoConexion::probar(&Demo).await)));
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Blocking).await)));

        let grande = pantalla(&mut a, 130, 34);
        for t in [LETRERO_CHICO[0], LLAMA_CHICA[2], "NAVEGACIÓN", "RED ISKANDAR", "Operativa", "BLOQUEADA", "--json"] {
            assert!(grande.contains(t), "falta {t} en:\n{grande}");
        }
        // Demo no ofrece todos los módulos: la red distingue unos de otros.
        assert!(grande.matches('●').count() > 1 && grande.matches('○').count() > 1, "{grande}");
        let ancha = pantalla(&mut a, 190, 50);
        assert!(ancha.contains(LETRERO[0]) && ancha.contains(LLAMA[3]), "{ancha}");
        // En 80x24 se omiten el marco y la red antes que la información.
        let chica = pantalla(&mut a, 80, 24);
        assert!(!chica.contains("NAVEGACIÓN") && !chica.contains("RED ISKANDAR"));
        for t in ["Operativa", "BLOQUEADA", "MÓDULOS", "Sin soporte", "--json"] {
            assert!(chica.contains(t), "falta {t} en:\n{chica}");
        }
        pulsar(&mut a, "?");
        assert!(pantalla(&mut a, 80, 24).contains("AYUDA"));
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

    #[tokio::test]
    async fn el_detalle_muestra_lo_que_la_lista_corta() {
        let auditoria = || async { Ok(reporte(Disposition::Informational).await) };
        let mut a = app(Vista::Clientes);
        a.recibir(0, Respuesta::Auditoria(auditoria().await));
        let mut clientes = Demo.listar(Default::default()).await.unwrap();
        let (nombre, correo) = ("Comercializadora de Ferretería y Pinturas", "compras@ferreteria.example.com");
        clientes[1].nombre = nombre.into();
        clientes[1].email = Some(correo.into());
        a.recibir(0, Respuesta::Clientes("".into(), Ok(clientes)));
        pulsar(&mut a, "j");
        let p = pantalla(&mut a, 80, 24);
        assert!(!p.contains(correo) && p.contains("Enter Detalle") && p.contains("q Salir"), "{p}");
        pulsar(&mut a, "\n");
        let p = pantalla(&mut a, 80, 24);
        for t in [nombre, correo, "Refaccionaria", "Esc Cerrar detalle"] {
            assert!(p.contains(t), "falta {t} en:\n{p}");
        }
        for (ancho, alto) in [(1, 1), (5, 3), (20, 6), (100, 28)] {
            pantalla(&mut a, ancho, alto);
        }
    }

    #[tokio::test]
    async fn existencia_solo_aparece_si_hay_datos() {
        let mut a = app(Vista::Articulos);
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)));
        let mut articulos = Demo.articulos(Default::default()).await.unwrap();
        articulos.iter_mut().for_each(|x| x.existencia = None);
        a.recibir(0, Respuesta::Articulos("".into(), Ok(articulos.clone())));
        assert!(!pantalla(&mut a, 80, 24).contains("Existencia"));
        articulos[0].existencia = Some(7.into());
        a.recibir(0, Respuesta::Articulos("".into(), Ok(articulos)));
        assert!(pantalla(&mut a, 80, 24).contains("Existencia"));
    }

    /// Una terminal diminuta no debe causar un panic en ninguna vista.
    #[tokio::test]
    async fn soporta_terminales_diminutas() {
        for vista in Vista::TODAS {
            let mut a = app(vista);
            a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)));
            a.recibir(0, Respuesta::Tablas(Demo.tablas().await.map_err(|e| e.to_string())));
            for (ancho, alto) in [(1, 1), (5, 3), (20, 6), (100, 28)] {
                pantalla(&mut a, ancho, alto);
                a.ayuda = !a.ayuda;
            }
        }
    }
}
