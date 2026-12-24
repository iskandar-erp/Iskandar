# Iskandar

> *El mismo fuego, traducido.*

**Integración open source de ERPs para América Latina.**

---

## Por qué existe Iskandar

En este momento, algún desarrollador en América Latina está mirando un ERP sin API, sin webhooks y con documentación que no se actualiza desde 2003. Necesita conectarlo a un dashboard, un agente de IA, un pipeline de automatización — cualquier cosa moderna. Y está solo.

Todos hemos estado ahí.

Este proyecto existe porque el open source nos dio herramientas cuando no podíamos pagar licencias. PostgreSQL cuando SQL Server estaba fuera de alcance. Linux cuando Windows no era opción. Python, Node, Tesseract, Electron — fuego que alguien encendió y nos pasó sin pedirnos nada.

Iskandar es nuestra forma de devolverlo.

---

## Qué hace

Iskandar es un framework en Rust que expone ERPs heredados como APIs REST modernas y limpias. Abstrae los detalles de implementación — DLLs nativas, protocolos propietarios, bases de datos Firebird — detrás de una interfaz universal de provider que cualquier ERP puede implementar.

Se compila a un binario único, sin dependencias: lo descargas y corre junto al ERP. Sin Python, sin runtime, sin virtualenv.

```rust
use iskandar_core::models::{CondicionPago, NuevaFactura, Renglon};
use iskandar_core::ERPClient;

let provider = registry.create("microsip", &config)?;
let erp = ERPClient::new(provider);

let factura = erp.facturas()?.crear(NuevaFactura {
    cliente_id: 1042.into(),
    condicion_pago: Some(CondicionPago::Contado),
    renglones: vec![Renglon {
        articulo_id: 88.into(),
        unidades: 3.into(),
        precio_unitario: None, // lo decide el ERP
        descuento_pctje: None,
        notas: None,
    }],
    fecha: None, // hoy
    folio: None, // folio automático
    moneda: None,
    descripcion: None,
    extra: Default::default(),
}).await?;
```

Una interfaz. Cualquier ERP.

---

## El ecosistema que cubrimos

Iskandar está construido para el paisaje de ERPs que realmente mueve los negocios latinoamericanos:

| País | ERPs |
|---|---|
| México | Microsip, CONTPAQi, Aspel |
| Colombia | Siigo, World Office |
| Perú / Chile | Defontana, Alegra |
| Centroamérica | Microsip |

Si tu ERP está en esta lista — o no está — puedes construir un provider para él.

---

## Arquitectura

```
iskandar/
├── Cargo.toml                      # Workspace
└── crates/
    ├── iskandar-core/              # Trait ERPProvider + ERPClient + modelos universales
    ├── iskandar-api/               # Rutas axum (capa HTTP opcional)
    ├── iskandar-cli/               # Binario `iskandar` (tui / mcp / serve / test / audit / schema)
    └── providers/
        └── iskandar-microsip/      # Wrapper libloading sobre ApiMicrosip.dll
```

El trait `ERPProvider` define el contrato. Los providers lo implementan. Al core no le importa cómo: DLL nativa, protocolo propietario o Firebird directo, todo el `unsafe` queda contenido dentro del provider.

Cada provider es un crate independiente con sus propias dependencias y su propia plataforma — Microsip necesita una DLL de Windows, Siigo necesitará un cliente REST, y ninguno contamina al resto. Contribuir un provider nuevo es crear un crate nuevo bajo `crates/providers/`, sin tocar nada más.

---

## Uso

```bash
iskandar tui --demo                        # conocer la interfaz, sin ERP
iskandar init                              # crea iskandar.toml
iskandar tui                               # interfaz de terminal, solo lectura
iskandar test --provider microsip --json   # sin interfaz: scripts y agentes
iskandar audit --provider microsip --json
iskandar schema --provider microsip --tabla CLIENTES --json
iskandar serve                             # API REST
iskandar mcp                               # servidor MCP para agentes de IA, solo lectura
```

Códigos de salida: `0` correcto, `1` error, `2` la auditoría encontró hallazgos bloqueantes.

### Desde otro equipo

El provider de Microsip solo corre en Windows, pero puedes usarlo desde macOS o Linux: Iskandar corre en Windows junto a la DLL y tú te conectas con `--url`.

En Windows, con `ISKANDAR_API_TOKEN` definido con un valor largo y aleatorio:

```powershell
iskandar serve
```

En tu equipo, un túnel SSH y el mismo token (necesitas el servidor OpenSSH activo en Windows):

```bash
ssh -N -L 8080:127.0.0.1:8080 usuario@equipo-windows
# en otra terminal
read -rs ISKANDAR_API_TOKEN && export ISKANDAR_API_TOKEN
iskandar tui --url http://127.0.0.1:8080
```

`--url` también funciona con `mcp`, `test`, `audit` y `schema` (excepto `--valores` y `--muestra`), y puede darse en `ISKANDAR_URL`. Iskandar no cifra el tráfico: sin túnel ni VPN, el token y los datos del ERP son visibles en la red. Por eso `serve` solo escucha en `127.0.0.1`; para abrirlo a la red hay que pedirlo con `--host 0.0.0.0`.

Para no dejar secretos en Windows, `serve --secretos-stdin` los recibe por la entrada estándar: líneas `ISKANDAR_API_TOKEN=...` e `ISKANDAR_MICROSIP_PASSWORD=...` y una línea vacía al final. El servidor termina cuando esa entrada se cierra.

### Agentes de IA

`iskandar mcp` es un servidor [MCP](https://modelcontextprotocol.io): un agente puede ver el estado de la conexión, la auditoría y el esquema, y buscar clientes y artículos. No puede escribir ni ejecutar SQL. En Claude Code:

```bash
claude mcp add iskandar -- iskandar mcp --demo                            # datos de ejemplo
claude mcp add iskandar -- iskandar --config /ruta/iskandar.toml mcp      # junto al ERP
claude mcp add iskandar -- iskandar --url http://127.0.0.1:8080 mcp       # desde otro equipo
```

La ruta de la configuración debe ser completa: el agente arranca Iskandar desde otra carpeta. Los secretos se toman del entorno en el que abres el agente (`ISKANDAR_API_TOKEN` con `--url`, `ISKANDAR_MICROSIP_PASSWORD` sin él).

Lo que ve el agente llega al proveedor del modelo. Por eso el identificador fiscal, el correo y el teléfono de los clientes se omiten, salvo que agregues `--datos-personales`. Aun sin esa opción, el agente puede buscar por identificador fiscal, completo o en parte, y así confirmar o deducir el de un cliente.

También se omite la ruta de la base. Si la auditoría encuentra hallazgos bloqueantes, no se entregan datos.

---

## Licencia

**AGPL v3.**

Si despliegas Iskandar como servicio y lo mejoras, compartes la mejora. Ese es el trato. Es el mismo trato que hicieron con nosotros las personas que construyeron nuestras herramientas.

---

## Cómo contribuir

Lee `CONTRIBUTING.md` antes de abrir un PR.

La contribución más valiosa ahora mismo es **un nuevo provider**. Si tienes acceso a un ERP que no está en la lista, tienes todo lo que necesitas para construir la siguiente pieza.

---

## Estado

`0.2.0-alpha` — Provider de Microsip en desarrollo activo.

No es production-ready. La arquitectura se está definiendo. Este es el momento correcto para influir en el diseño.

---

## Construido por

[DCA Analytics](https://portafoliodca.netlify.app) — Tlalnepantla, Estado de México.

Nombrado en honor a Alejandro de Macedonia — un muchacho de la periferia que redibujó el mapa del mundo conocido con audacia y muy pocos recursos.

Sabemos cómo se siente.
