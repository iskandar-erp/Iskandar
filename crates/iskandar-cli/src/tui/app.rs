//! Estado de la TUI y reacción a teclas y respuestas. Sin entrada/salida:
//! [`App::pendientes`] dice qué consultar y [`App::recibir`] guarda el
//! resultado.

use iskandar_core::models::{Articulo, Cliente};
use iskandar_core::{AuditReport, Columna, EstadoConexion, Finding};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;

use crate::cliente::InfoProvider;

/// Máximo de clientes o artículos por consulta.
pub const LIMITE: u32 = 200;
const PAGINA: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Vista {
    #[default]
    Inicio,
    Auditoria,
    Esquema,
    Clientes,
    Articulos,
}

impl Vista {
    pub const TODAS: [Vista; 5] =
        [Vista::Inicio, Vista::Auditoria, Vista::Esquema, Vista::Clientes, Vista::Articulos];

    pub fn titulo(self) -> &'static str {
        match self {
            Vista::Inicio => "Inicio",
            Vista::Auditoria => "Auditoría",
            Vista::Esquema => "Esquema",
            Vista::Clientes => "Clientes",
            Vista::Articulos => "Artículos",
        }
    }

    pub fn con_filtro(self) -> bool {
        matches!(self, Vista::Esquema | Vista::Clientes | Vista::Articulos)
    }

    /// Si Enter abre el detalle de la fila seleccionada.
    pub fn con_ficha(self) -> bool {
        matches!(self, Vista::Clientes | Vista::Articulos)
    }

    fn mover(self, pasos: usize) -> Vista {
        Self::TODAS[(self as usize + pasos) % Self::TODAS.len()]
    }
}

#[derive(Debug, Default)]
pub enum Carga<T> {
    #[default]
    Pendiente,
    Cargando,
    Lista(T),
    Error(String),
}

impl<T> Carga<T> {
    pub fn lista(&self) -> Option<&T> {
        match self {
            Carga::Lista(t) => Some(t),
            _ => None,
        }
    }

    /// Si falta pedirla, la marca en curso y devuelve `true`.
    fn iniciar(&mut self) -> bool {
        let falta = matches!(self, Carga::Pendiente);
        if falta {
            *self = Carga::Cargando;
        }
        falta
    }
}

impl<T> From<Result<T, String>> for Carga<T> {
    fn from(r: Result<T, String>) -> Self {
        r.map_or_else(Carga::Error, Carga::Lista)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Peticion {
    Estado,
    Auditoria,
    Tablas,
    Columnas(String),
    Clientes(String),
    Articulos(String),
}

pub enum Respuesta {
    Estado(Result<EstadoConexion, String>),
    Auditoria(Result<AuditReport, String>),
    Tablas(Result<Vec<String>, String>),
    Columnas(String, Result<Vec<Columna>, String>),
    Clientes(String, Result<Vec<Cliente>, String>),
    Articulos(String, Result<Vec<Articulo>, String>),
}

/// Datos del provider actual; se descartan completos al cambiar de provider.
#[derive(Default)]
pub struct Datos {
    pub estado: Carga<EstadoConexion>,
    pub auditoria: Carga<AuditReport>,
    pub tablas: Carga<Vec<String>>,
    /// Tabla abierta en la vista de esquema.
    pub abierta: Option<String>,
    pub columnas: Carga<Vec<Columna>>,
    pub clientes: Carga<Vec<Cliente>>,
    pub articulos: Carga<Vec<Articulo>>,
    /// Filtro aplicado, por vista.
    filtros: [String; Vista::TODAS.len()],
    seleccion: [TableState; Vista::TODAS.len()],
}

pub struct App {
    pub origen: String,
    pub sin_cifrar: bool,
    pub avisos: Vec<String>,
    providers: Vec<InfoProvider>,
    actual: usize,
    pub vista: Vista,
    /// Entrada marcada en la navegación. Solo difiere de `vista` en Inicio,
    /// donde las flechas la mueven y Enter la abre.
    pub menu: usize,
    pub ayuda: bool,
    pub datos: Datos,
    /// Texto en edición; `None` si no se está escribiendo un filtro.
    pub edicion: Option<String>,
    /// Detalle abierto del cliente o artículo seleccionado.
    pub ficha: bool,
    /// Desplazamiento del panel de detalle.
    pub desplazamiento: u16,
    epoca: u64,
    pub salir: bool,
}

/// Si la auditoría permite consultar datos del ERP.
#[derive(Debug, PartialEq, Eq)]
pub enum Acceso {
    Permitido,
    Bloqueado,
    /// Falta el resultado de la auditoría, o no se pudo obtener.
    SinAuditoria,
}

impl App {
    pub fn new(
        origen: String,
        sin_cifrar: bool,
        providers: Vec<InfoProvider>,
        inicial: Option<String>,
        vista: Vista,
        avisos: Vec<String>,
    ) -> Result<Self, String> {
        let actual = match inicial {
            None if providers.is_empty() => return Err("no hay ningún provider activo".into()),
            None => 0,
            Some(p) => providers
                .iter()
                .position(|i| i.name == p)
                .ok_or_else(|| format!("el provider '{p}' no está activo en {origen}"))?,
        };
        Ok(Self {
            origen,
            sin_cifrar,
            avisos,
            providers,
            actual,
            vista,
            menu: vista as usize,
            ayuda: false,
            datos: Datos::default(),
            edicion: None,
            ficha: false,
            desplazamiento: 0,
            epoca: 0,
            salir: false,
        })
    }

    pub fn provider(&self) -> &InfoProvider {
        &self.providers[self.actual]
    }

    pub fn hay_varios_providers(&self) -> bool {
        self.providers.len() > 1
    }

    pub fn epoca(&self) -> u64 {
        self.epoca
    }

    pub fn filtro(&self) -> &str {
        &self.datos.filtros[self.vista as usize]
    }

    pub fn seleccion(&mut self) -> &mut TableState {
        &mut self.datos.seleccion[self.vista as usize]
    }

    /// Si el provider ofrece lo que muestra la vista actual.
    pub fn disponible(&self) -> bool {
        let c = &self.provider().capacidades;
        match self.vista {
            Vista::Inicio => true,
            Vista::Auditoria => c.security,
            Vista::Esquema => c.esquema,
            Vista::Clientes => c.clientes,
            Vista::Articulos => c.inventario,
        }
    }

    /// La misma regla con la que `serve` decide si arranca: con hallazgos
    /// bloqueantes no se leen datos del ERP.
    pub fn acceso(&self) -> Acceso {
        if !self.provider().capacidades.security {
            return Acceso::Permitido;
        }
        match self.datos.auditoria.lista() {
            Some(r) if r.gate().is_clear() => Acceso::Permitido,
            Some(_) => Acceso::Bloqueado,
            None => Acceso::SinAuditoria,
        }
    }

    /// Consultas que necesita la vista actual y que nadie ha pedido aún. Las
    /// marca en curso, así que llamarla de más no repite ninguna.
    pub fn pendientes(&mut self) -> Vec<Peticion> {
        let mut p = Vec::new();
        if !self.disponible() {
            return p;
        }
        let filtro = self.filtro().to_string();
        match self.vista {
            Vista::Inicio => {
                if self.datos.estado.iniciar() {
                    p.push(Peticion::Estado);
                }
                if self.provider().capacidades.security && self.datos.auditoria.iniciar() {
                    p.push(Peticion::Auditoria);
                }
            }
            Vista::Auditoria => {
                if self.datos.auditoria.iniciar() {
                    p.push(Peticion::Auditoria);
                }
            }
            Vista::Esquema => {
                if self.datos.tablas.iniciar() {
                    p.push(Peticion::Tablas);
                }
                if let Some(t) = self.datos.abierta.clone() {
                    if self.datos.columnas.iniciar() {
                        p.push(Peticion::Columnas(t));
                    }
                }
            }
            Vista::Clientes | Vista::Articulos => match self.acceso() {
                Acceso::Permitido if self.vista == Vista::Clientes => {
                    if self.datos.clientes.iniciar() {
                        p.push(Peticion::Clientes(filtro));
                    }
                }
                Acceso::Permitido => {
                    if self.datos.articulos.iniciar() {
                        p.push(Peticion::Articulos(filtro));
                    }
                }
                Acceso::SinAuditoria => {
                    if self.datos.auditoria.iniciar() {
                        p.push(Peticion::Auditoria);
                    }
                }
                Acceso::Bloqueado => {}
            },
        }
        p
    }

    /// Guarda una respuesta, salvo que ya no corresponda a lo que se muestra:
    /// de otro provider o de antes de recargar (`epoca`), o de otro filtro.
    pub fn recibir(&mut self, epoca: u64, respuesta: Respuesta) {
        if epoca != self.epoca {
            return;
        }
        let d = &mut self.datos;
        match respuesta {
            Respuesta::Estado(r) => d.estado = r.into(),
            Respuesta::Auditoria(r) => d.auditoria = r.into(),
            Respuesta::Tablas(r) => d.tablas = r.into(),
            Respuesta::Columnas(t, r) if d.abierta.as_ref() == Some(&t) => d.columnas = r.into(),
            Respuesta::Clientes(f, r) if d.filtros[Vista::Clientes as usize] == f => {
                d.clientes = r.into()
            }
            Respuesta::Articulos(f, r) if d.filtros[Vista::Articulos as usize] == f => {
                d.articulos = r.into()
            }
            _ => return,
        }
        self.ajustar_seleccion();
    }

    pub fn tecla(&mut self, tecla: KeyEvent) {
        let ctrl = tecla.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && tecla.code == KeyCode::Char('c') {
            self.salir = true;
            return;
        }
        if self.edicion.is_some() {
            return self.tecla_en_filtro(tecla, ctrl);
        }
        if self.ayuda {
            self.ayuda = false;
            return;
        }
        match tecla.code {
            KeyCode::F(1) | KeyCode::Char('?') => self.ayuda = true,
            KeyCode::Char('q') => self.salir = true,
            KeyCode::Char(c @ '1'..='5') => {
                self.ir_a(Vista::TODAS[c as usize - '1' as usize]);
            }
            KeyCode::Tab | KeyCode::Right => self.ir_a(self.vista.mover(1)),
            KeyCode::BackTab | KeyCode::Left => {
                self.ir_a(self.vista.mover(Vista::TODAS.len() - 1))
            }
            KeyCode::Down | KeyCode::Char('j') if self.vista == Vista::Inicio => {
                self.menu = (self.menu + 1).min(Vista::TODAS.len() - 1);
            }
            KeyCode::Up | KeyCode::Char('k') if self.vista == Vista::Inicio => {
                self.menu = self.menu.saturating_sub(1);
            }
            KeyCode::Enter if self.vista == Vista::Inicio => self.ir_a(Vista::TODAS[self.menu]),
            KeyCode::Down | KeyCode::Char('j') => self.seleccionar(|i, _| i + 1),
            KeyCode::Up | KeyCode::Char('k') => self.seleccionar(|i, _| i.saturating_sub(1)),
            KeyCode::PageDown => self.seleccionar(|i, _| i + PAGINA),
            KeyCode::PageUp => self.seleccionar(|i, _| i.saturating_sub(PAGINA)),
            KeyCode::Home => self.seleccionar(|_, _| 0),
            KeyCode::End => self.seleccionar(|_, n| n),
            KeyCode::Char('J') => self.desplazamiento = self.desplazamiento.saturating_add(1),
            KeyCode::Char('K') => self.desplazamiento = self.desplazamiento.saturating_sub(1),
            KeyCode::Enter if self.vista == Vista::Esquema => self.abrir_tabla(),
            KeyCode::Enter if self.vista.con_ficha() && self.total() > 0 => {
                self.ficha = !self.ficha;
                self.desplazamiento = 0;
            }
            KeyCode::F(2) | KeyCode::Char('/') if self.vista.con_filtro() => {
                self.edicion = Some(self.filtro().to_string());
            }
            // Un paso atrás cada vez; salir es con q.
            KeyCode::Esc if self.ficha => self.ficha = false,
            KeyCode::Esc if !self.filtro().is_empty() => self.aplicar_filtro(String::new()),
            KeyCode::Esc => self.ir_a(Vista::Inicio),
            KeyCode::F(3) | KeyCode::Char('r') => self.recargar(),
            KeyCode::Char('p') if self.hay_varios_providers() => {
                self.actual = (self.actual + 1) % self.providers.len();
                self.datos = Datos::default();
                self.ficha = false;
                self.desplazamiento = 0;
                self.epoca += 1;
            }
            _ => {}
        }
    }

    fn tecla_en_filtro(&mut self, tecla: KeyEvent, ctrl: bool) {
        let Some(texto) = &mut self.edicion else { return };
        match tecla.code {
            KeyCode::Enter => {
                let texto = std::mem::take(texto);
                self.edicion = None;
                self.aplicar_filtro(texto);
            }
            KeyCode::Esc => self.edicion = None,
            KeyCode::Backspace => {
                texto.pop();
            }
            // AltGr llega como Ctrl+Alt en Windows y sí escribe caracteres.
            KeyCode::Char(c) if !ctrl || tecla.modifiers.contains(KeyModifiers::ALT) => {
                texto.push(c)
            }
            _ => {}
        }
    }

    fn ir_a(&mut self, vista: Vista) {
        self.menu = vista as usize;
        if vista != self.vista {
            self.vista = vista;
            self.ficha = false;
            self.desplazamiento = 0;
            // Sus datos pudieron llegar mientras se veía otra vista.
            self.ajustar_seleccion();
        }
    }

    fn aplicar_filtro(&mut self, texto: String) {
        let texto = texto.trim().to_string();
        if !self.vista.con_filtro() || texto == self.filtro() {
            return;
        }
        self.datos.filtros[self.vista as usize] = texto;
        self.ficha = false;
        match self.vista {
            Vista::Clientes => self.datos.clientes = Carga::Pendiente,
            Vista::Articulos => self.datos.articulos = Carga::Pendiente,
            // Las tablas ya están todas en memoria.
            _ => {}
        }
        *self.seleccion() = TableState::default();
        self.ajustar_seleccion();
    }

    fn recargar(&mut self) {
        let d = &mut self.datos;
        match self.vista {
            Vista::Inicio => {
                d.estado = Carga::Pendiente;
                d.auditoria = Carga::Pendiente;
            }
            Vista::Auditoria => d.auditoria = Carga::Pendiente,
            Vista::Esquema => {
                d.tablas = Carga::Pendiente;
                d.columnas = Carga::Pendiente;
            }
            // También la auditoría: pudo cambiar si se permite leer datos.
            Vista::Clientes => {
                d.auditoria = Carga::Pendiente;
                d.clientes = Carga::Pendiente;
            }
            Vista::Articulos => {
                d.auditoria = Carga::Pendiente;
                d.articulos = Carga::Pendiente;
            }
        }
        // Lo que siga en curso para otras vistas se descartará al llegar.
        self.epoca += 1;
        let d = &mut self.datos;
        reiniciar(&mut d.estado);
        reiniciar(&mut d.auditoria);
        reiniciar(&mut d.tablas);
        reiniciar(&mut d.columnas);
        reiniciar(&mut d.clientes);
        reiniciar(&mut d.articulos);
    }

    fn abrir_tabla(&mut self) {
        let Some(i) = self.seleccion().selected() else { return };
        let Some(tabla) = self.tablas_visibles().get(i).map(|t| t.to_string()) else { return };
        if self.datos.abierta.as_ref() != Some(&tabla) {
            self.datos.abierta = Some(tabla);
            self.datos.columnas = Carga::Pendiente;
            self.desplazamiento = 0;
        }
    }

    /// Tablas que cumplen el filtro; mientras se escribe, el texto en edición.
    pub fn tablas_visibles(&self) -> Vec<&str> {
        let filtro = self.edicion.as_deref().unwrap_or(self.filtro()).trim().to_uppercase();
        self.datos
            .tablas
            .lista()
            .into_iter()
            .flatten()
            .map(String::as_str)
            .filter(|t| t.to_uppercase().contains(&filtro))
            .collect()
    }

    /// Hallazgos con los bloqueantes primero y luego por severidad.
    pub fn hallazgos(&self) -> Vec<&Finding> {
        self.datos.auditoria.lista().map(AuditReport::ordenados).unwrap_or_default()
    }

    fn total(&self) -> usize {
        match self.vista {
            Vista::Inicio => 0,
            Vista::Auditoria => self.hallazgos().len(),
            Vista::Esquema => self.tablas_visibles().len(),
            Vista::Clientes => self.datos.clientes.lista().map_or(0, Vec::len),
            Vista::Articulos => self.datos.articulos.lista().map_or(0, Vec::len),
        }
    }

    fn seleccionar(&mut self, nueva: impl Fn(usize, usize) -> usize) {
        let total = self.total();
        if total == 0 {
            return;
        }
        let actual = self.seleccion().selected().unwrap_or(0);
        let i = nueva(actual, total).min(total - 1);
        if i != actual {
            self.seleccion().select(Some(i));
            if self.vista == Vista::Auditoria || self.ficha {
                self.desplazamiento = 0;
            }
        }
    }

    /// Mantiene la selección dentro de la lista cuando esta cambia.
    fn ajustar_seleccion(&mut self) {
        let total = self.total();
        let i = self.seleccion().selected().unwrap_or(0);
        self.seleccion().select((total > 0).then(|| i.min(total.saturating_sub(1))));
    }
}

fn reiniciar<T>(carga: &mut Carga<T>) {
    if matches!(carga, Carga::Cargando) {
        *carga = Carga::Pendiente;
    }
}

#[cfg(test)]
pub mod tests {
    use iskandar_core::{ClientesModule, Disposition, ERPProvider, SecurityAudit};

    use super::*;
    use crate::demo::Demo;

    pub fn app(vista: Vista) -> App {
        let info = |name: &str| InfoProvider {
            name: name.into(),
            capacidades: Demo.capacidades(),
        };
        App::new("local".into(), false, vec![info("a"), info("b")], None, vista, vec![]).unwrap()
    }

    pub fn pulsar(app: &mut App, teclas: &str) {
        for c in teclas.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\u{1b}' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            app.tecla(KeyEvent::from(code));
        }
    }

    pub async fn reporte(disposicion: Disposition) -> AuditReport {
        let mut r = Demo.security_audit().await.unwrap();
        r.findings[0].disposition = disposicion;
        r
    }

    #[test]
    fn no_repite_consultas_en_curso() {
        let mut a = app(Vista::Inicio);
        assert_eq!(a.pendientes(), [Peticion::Estado, Peticion::Auditoria]);
        assert!(a.pendientes().is_empty());
        pulsar(&mut a, "r");
        assert_eq!(a.pendientes(), [Peticion::Estado, Peticion::Auditoria]);
    }

    #[tokio::test]
    async fn los_datos_esperan_a_la_auditoria() {
        let mut a = app(Vista::Clientes);
        assert_eq!(a.pendientes(), [Peticion::Auditoria]);
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Blocking).await)));
        assert_eq!(a.acceso(), Acceso::Bloqueado);
        assert!(a.pendientes().is_empty());

        // Al recargar se vuelve a auditar; sin bloqueantes, ya se consulta.
        pulsar(&mut a, "r");
        assert_eq!(a.pendientes(), [Peticion::Auditoria]);
        a.recibir(1, Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)));
        assert_eq!(a.pendientes(), [Peticion::Clientes("".into())]);
    }

    #[test]
    fn si_la_auditoria_falla_no_se_leen_datos() {
        let mut a = app(Vista::Articulos);
        a.pendientes();
        a.recibir(0, Respuesta::Auditoria(Err("sin red".into())));
        assert_eq!(a.acceso(), Acceso::SinAuditoria);
        assert!(a.pendientes().is_empty());
    }

    #[test]
    fn descarta_respuestas_de_otro_provider_o_filtro() {
        let mut a = app(Vista::Esquema);
        a.pendientes();
        pulsar(&mut a, "p");
        assert_eq!(a.provider().name, "b");
        a.recibir(0, Respuesta::Tablas(Ok(vec!["DE_A".into()])));
        assert!(a.datos.tablas.lista().is_none());

        a.ir_a(Vista::Clientes);
        pulsar(&mut a, "/ana\n");
        a.recibir(a.epoca(), Respuesta::Clientes("".into(), Ok(vec![])));
        assert!(a.datos.clientes.lista().is_none());
    }

    #[test]
    fn filtra_tablas_y_abre_la_seleccionada() {
        let mut a = app(Vista::Esquema);
        a.pendientes();
        let tablas = ["ARTICULOS", "CLIENTES", "DIRS_CLIENTES"].map(String::from).to_vec();
        a.recibir(0, Respuesta::Tablas(Ok(tablas)));
        // 'q' dentro del filtro es texto, no salir.
        pulsar(&mut a, "/q");
        assert!(!a.salir && a.tablas_visibles().is_empty());
        pulsar(&mut a, "\u{1b}/client\n");
        assert_eq!(a.tablas_visibles(), ["CLIENTES", "DIRS_CLIENTES"]);
        pulsar(&mut a, "jjj\n");
        assert_eq!(a.pendientes(), [Peticion::Columnas("DIRS_CLIENTES".into())]);
        // Esc quita el filtro.
        pulsar(&mut a, "\u{1b}");
        assert_eq!(a.tablas_visibles().len(), 3);
        // Sin filtro que quitar, vuelve a Inicio; ahí no hace nada.
        pulsar(&mut a, "\u{1b}\u{1b}");
        assert!(a.vista == Vista::Inicio && !a.salir);
        pulsar(&mut a, "q");
        assert!(a.salir);
    }

    #[tokio::test]
    async fn marca_la_primera_fila_de_lo_cargado_desde_otra_vista() {
        let mut a = app(Vista::Inicio);
        a.recibir(0, Respuesta::Auditoria(Ok(reporte(Disposition::Informational).await)));
        pulsar(&mut a, "2");
        assert_eq!(a.seleccion().selected(), Some(0));
    }

    #[test]
    fn el_menu_de_inicio_se_recorre_y_abre_vistas() {
        let mut a = app(Vista::Inicio);
        pulsar(&mut a, "kjjj");
        assert_eq!((a.vista, a.menu), (Vista::Inicio, 3));
        pulsar(&mut a, "\n");
        assert_eq!(a.vista, Vista::Clientes);
        // En las demás vistas las flechas mueven la lista, no el menú.
        pulsar(&mut a, "j");
        assert_eq!(a.menu, 3);
        a.tecla(KeyEvent::from(KeyCode::F(2)));
        assert!(a.edicion.is_some());
    }

    #[tokio::test]
    async fn enter_abre_el_detalle_y_esc_lo_cierra_antes_que_el_filtro() {
        let mut a = app(Vista::Clientes);
        pulsar(&mut a, "\n");
        assert!(!a.ficha, "sin filas no hay detalle");
        pulsar(&mut a, "/a\n");
        let clientes = Demo.listar(Default::default()).await.unwrap();
        a.recibir(0, Respuesta::Clientes("a".into(), Ok(clientes)));
        pulsar(&mut a, "\nj");
        assert!(a.ficha && a.seleccion().selected() == Some(1));
        pulsar(&mut a, "\u{1b}");
        assert!(!a.ficha && a.filtro() == "a");
        pulsar(&mut a, "\n5");
        assert!(!a.ficha);
    }

    #[test]
    fn cualquier_tecla_cierra_la_ayuda_sin_hacer_nada_mas() {
        let mut a = app(Vista::Inicio);
        a.tecla(KeyEvent::from(KeyCode::F(1)));
        assert!(a.ayuda);
        pulsar(&mut a, "q");
        assert!(!a.ayuda && !a.salir);
    }
}
