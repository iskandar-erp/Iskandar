//! Dibuja el estado de la TUI. Usa los colores de la terminal, salvo el
//! degradado de la marca (paleta de 256), y nunca depende solo del color para
//! distinguir algo.

use iskandar_core::{Finding, Severity};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::Frame;

use super::app::{Acceso, App, Carga, Vista, LIMITE};
use super::arte::{LETRERO, LLAMA};

/// Degradado de la marca, de amarillo a rojo.
const FUEGO: [u8; 6] = [220, 214, 208, 202, 166, 160];
/// Tonos medios, legibles sobre fondo claro u oscuro.
const ACENTO: Color = Color::Indexed(208);
const BORDE: Color = Color::Indexed(166);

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
            Vista::Inicio => inicio(frame, cuerpo, app),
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
        Vista::Inicio => ayuda.extend(["1-5 ir a", "J/K desplazar"]),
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

/// Líneas de arte con el degradado de la marca, de arriba a abajo.
fn con_fuego(arte: &[&'static str]) -> Vec<Line<'static>> {
    arte.iter()
        .enumerate()
        .map(|(i, l)| Line::from(*l).fg(Color::Indexed(FUEGO[i * FUEGO.len() / arte.len()])))
        .collect()
}

fn inicio(frame: &mut Frame, area: Rect, app: &mut App) {
    const IZQUIERDA: u16 = 36;
    let ancho_letrero = LETRERO[0].chars().count() as u16;

    let info = resumen(app);
    let con_llama = area.width >= IZQUIERDA + 50;
    let ancho_info = area.width.saturating_sub(4 + if con_llama { IZQUIERDA } else { 0 });
    let mut alto = alto_envuelto(&info, ancho_info);
    if con_llama {
        alto = alto.max(LLAMA.len() + 4);
    }
    let alto = u16::try_from(alto + 2).unwrap_or(u16::MAX);

    // El letrero solo si no le quita espacio a la información.
    let alto_letrero = LETRERO.len() as u16 + 2;
    let con_letrero = area.width > ancho_letrero && area.height >= alto + alto_letrero;
    let [arriba, panel, _] = Layout::vertical([
        Constraint::Length(if con_letrero { alto_letrero } else { 0 }),
        Constraint::Length(alto),
        Constraint::Fill(1),
    ])
    .areas(area);

    if con_letrero {
        let mut lineas = vec![Line::default()];
        lineas.extend(con_fuego(&LETRERO));
        frame.render_widget(Paragraph::new(lineas), arriba.inner(Margin::new(1, 0)));
    }

    let titulo = concat!(" Iskandar v", env!("CARGO_PKG_VERSION"), " · AGPL-3.0 ");
    let bloque = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDE))
        .title(Line::from(titulo).fg(ACENTO).bold().centered());
    let interior = bloque.inner(panel).inner(Margin::new(1, 0));
    frame.render_widget(bloque, panel);

    let [izquierda, derecha] = Layout::horizontal([
        Constraint::Length(if con_llama { IZQUIERDA } else { 0 }),
        Constraint::Fill(1),
    ])
    .areas(interior);
    if con_llama {
        let mut lineas = con_fuego(&LLAMA);
        lineas.extend([
            Line::default(),
            Line::from("El mismo fuego, traducido.").italic(),
            Line::from(format!("{} · {}", app.provider().name, app.origen)).dim(),
        ]);
        frame.render_widget(Paragraph::new(lineas).centered(), izquierda);
    }
    texto_desplazable(frame, derecha, app, info);
}

/// Lo que hay que saber al abrir Iskandar: si conecta, si es seguro y qué se
/// puede hacer.
fn resumen(app: &App) -> Vec<Line<'static>> {
    let titulo = |t: &'static str| Line::from(t).fg(ACENTO).bold();
    let nombre = app.provider().name.clone();

    let mut l = vec![titulo("Conexión")];
    match &app.datos.estado {
        Carga::Lista(e) => {
            let provider = format!("{} v{}  ", e.provider, e.version);
            l.push(Line::from(vec![
                provider.into(),
                match e.conexion.ok {
                    true => "OK".green().bold(),
                    false => "FALLÓ".red().bold(),
                },
            ]));
            if let Some(error) = &e.conexion.error {
                l.push(Line::from(error.clone()).red());
            }
        }
        Carga::Error(e) => l.push(Line::from(format!("Error: {e} (r para reintentar)")).red()),
        _ => l.push(Line::from("Consultando…").dim()),
    }

    l.extend([Line::default(), titulo("Seguridad")]);
    l.push(match &app.datos.auditoria {
        _ if !app.provider().capacidades.security => {
            Line::from("Este provider no ofrece auditoría").dim()
        }
        Carga::Lista(r) => {
            let total = r.findings.len();
            match r.findings.iter().filter(|f| f.is_blocking()).count() {
                0 => Line::from(vec![
                    "Sin bloqueos".green().bold(),
                    format!("  {total} hallazgo(s)").into(),
                ]),
                n => Line::from(vec![
                    "BLOQUEADA".red().bold(),
                    format!("  {n} de {total} hallazgo(s): presiona 2 para resolverlos").into(),
                ]),
            }
        }
        Carga::Error(e) => Line::from(format!("No se pudo auditar: {e}")).red(),
        _ => Line::from("Auditando…").dim(),
    });

    let c = &app.provider().capacidades;
    let (si, no): (Vec<_>, Vec<_>) = [
        ("clientes", c.clientes),
        ("facturas", c.facturas),
        ("pedidos", c.pedidos),
        ("inventario", c.inventario),
        ("compras", c.compras),
        ("cuentas por cobrar", c.cxc),
        ("contabilidad", c.contabilidad),
        ("auditoría", c.security),
        ("esquema", c.esquema),
    ]
    .into_iter()
    .partition(|(_, activo)| *activo);
    let nombres = |v: Vec<(&str, bool)>| v.iter().map(|m| m.0).collect::<Vec<_>>().join(", ");
    l.extend([Line::default(), titulo("Módulos")]);
    if !si.is_empty() {
        l.push(Line::from(vec!["disponibles: ".dim(), nombres(si).into()]));
    }
    if !no.is_empty() {
        l.push(Line::from(format!("sin soporte: {}", nombres(no))).dim());
    }

    l.extend([Line::default(), titulo("Vistas")]);
    for (tecla, vista, texto) in [
        ("2", Vista::Auditoria, "riesgos de la conexión y cómo resolverlos"),
        ("3", Vista::Esquema, "tablas y columnas de la base"),
        ("4", Vista::Clientes, "buscar clientes"),
        ("5", Vista::Articulos, "buscar artículos y precios"),
    ] {
        l.push(Line::from(vec![
            format!("{tecla} ").fg(ACENTO),
            format!("{:<11}", vista.titulo()).into(),
            texto.dim(),
        ]));
    }

    let url = match app.origen.starts_with("http") {
        true => format!(" --url {}", app.origen),
        false => String::new(),
    };
    l.extend([
        Line::default(),
        titulo("Scripts y agentes"),
        Line::from(format!("iskandar test --provider {nombre} --json{url}")),
        Line::from("iskandar --help".to_string()).dim(),
    ]);
    if !app.avisos.is_empty() {
        l.extend([Line::default(), titulo("Providers no disponibles")]);
        l.extend(app.avisos.iter().map(|a| Line::from(a.clone()).yellow()));
    }
    l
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
        let titulos = ["ID", "Nombre", "ID fiscal", "Teléfono", "Correo"];
        let clientes = app.datos.clientes.lista().into_iter().flatten();
        let filas: Vec<[String; 5]> = clientes
            .map(|c| {
                [
                    c.id.to_string(),
                    c.nombre.clone(),
                    c.id_fiscal
                        .as_ref()
                        .map(|f| f.valor.clone())
                        .unwrap_or_default(),
                    c.telefono.clone().unwrap_or_default(),
                    c.email.clone().unwrap_or_default(),
                ]
            })
            .collect();
        let ancho = |i: usize| ancho_completo(area, titulos[i], filas.iter().map(|f| &f[i]));
        let anchos = vec![
            ancho(0),
            Constraint::Fill(3),
            ancho(2),
            ancho(3),
            Constraint::Fill(2),
        ];
        (
            filas.into_iter().map(Row::new).collect(),
            Row::new(titulos),
            anchos,
        )
    } else {
        if sin_datos(frame, area, titulo, &app.datos.articulos) {
            return;
        }
        let articulos = app
            .datos
            .articulos
            .lista()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let filas = articulos.iter().map(|a| {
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
                ancho_completo(area, "ID", articulos.iter().map(|a| a.id.to_string())),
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

/// Ancho para que los valores de una columna quepan enteros, hasta un cuarto
/// de la pantalla: a un identificador cortado no se le nota que lo está.
fn ancho_completo(
    area: Rect,
    titulo: &str,
    valores: impl Iterator<Item = impl AsRef<str>>,
) -> Constraint {
    let ancho = |texto: &str| Span::raw(texto).width();
    let maximo = valores
        .map(|v| ancho(v.as_ref()))
        .fold(ancho(titulo), usize::max);
    Constraint::Length(
        u16::try_from(maximo)
            .unwrap_or(u16::MAX)
            .min(area.width / 4),
    )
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

fn panel_desplazable(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    titulo: &str,
    lineas: Vec<Line<'static>>,
) {
    let bloque = Block::bordered().title(titulo.to_string());
    let interior = bloque.inner(area);
    frame.render_widget(bloque, area);
    texto_desplazable(frame, interior, app, lineas);
}

/// Texto con el desplazamiento de J/K, sin dejar pasar del final.
fn texto_desplazable(frame: &mut Frame, area: Rect, app: &mut App, lineas: Vec<Line<'static>>) {
    let maximo = alto_envuelto(&lineas, area.width).saturating_sub(area.height as usize);
    app.desplazamiento = app.desplazamiento.min(u16::try_from(maximo).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lineas).wrap(Wrap { trim: false }).scroll((app.desplazamiento, 0)),
        area,
    );
}

/// Estimación de las líneas ya envueltas; una de más por el corte por palabras.
fn alto_envuelto(lineas: &[Line], ancho: u16) -> usize {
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
    use iskandar_core::models::{EntidadId, IdFiscal, Pais};
    use iskandar_core::{
        ClientesModule, Disposition, EsquemaModule, EstadoConexion, InventarioModule,
    };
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
    async fn inicio_resume_y_se_adapta_al_tamano() {
        let mut a = app(Vista::Inicio);
        assert!(pantalla(&mut a, 120, 45).contains("Consultando"));
        a.recibir(0, Respuesta::Estado(Ok(EstadoConexion::probar(&Demo).await)));
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Blocking).await)));

        let grande = pantalla(&mut a, 120, 45);
        for t in [LETRERO[0].trim_end(), LLAMA[8].trim(), "OK", "BLOQUEADA", "--json"] {
            assert!(grande.contains(t), "falta {t} en:\n{grande}");
        }
        // En 80x24 se omite el arte antes que la información.
        let chica = pantalla(&mut a, 80, 24);
        assert!(!chica.contains(LETRERO[0].trim_end()) && !chica.contains(LLAMA[8].trim()));
        assert!(chica.contains("BLOQUEADA") && chica.contains("Módulos"), "{chica}");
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

    /// A un RFC cortado no se le nota que le falta el final.
    #[tokio::test]
    async fn las_listas_muestran_completos_los_identificadores() {
        // RFC con guiones, como los guarda Microsip, y CURP (los genéricos).
        let fiscales = ["XAXX-010101-000", "XEXX010101HNEXXXA4"];
        let (telefono, id) = ("(55) 5555-0100 x12", "CTE-000000042");
        let mut clientes = Demo.listar(Default::default()).await.unwrap();
        for (c, valor) in clientes.iter_mut().zip(fiscales) {
            c.id_fiscal = Some(IdFiscal {
                pais: Pais::Mexico,
                valor: valor.into(),
            });
        }
        clientes[2].telefono = Some(telefono.into());
        clientes[3].id = EntidadId::Texto(id.into());

        let mut a = app(Vista::Clientes);
        a.recibir(
            0,
            Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)),
        );
        a.recibir(0, Respuesta::Clientes("".into(), Ok(clientes)));
        for ancho in [80, 160] {
            let p = pantalla(&mut a, ancho, 24);
            for valor in fiscales.into_iter().chain([telefono, id]) {
                assert!(p.contains(valor), "falta {valor} en:\n{p}");
            }
        }

        let mut articulos = Demo.articulos(Default::default()).await.unwrap();
        articulos[0].id = EntidadId::Texto(id.into());
        a.vista = Vista::Articulos;
        a.recibir(0, Respuesta::Articulos("".into(), Ok(articulos)));
        let p = pantalla(&mut a, 80, 24);
        assert!(p.contains(id), "falta {id} en:\n{p}");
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
