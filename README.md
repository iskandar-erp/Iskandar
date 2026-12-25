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
use iskandar_core::models::{NuevaFactura, Renglon};
use iskandar_core::ERPClient;

let provider = registry.create("microsip", &config)?;
let erp = ERPClient::new(provider);

let factura = erp.facturas()?.crear(NuevaFactura {
    cliente_id: 1042.into(),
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
    ├── iskandar-cli/               # Binario `iskandar` (tui / serve / test / audit / schema)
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
```

Códigos de salida: `0` correcto, `1` error, `2` la auditoría encontró hallazgos bloqueantes.

### Desde otro equipo

El provider de Microsip solo corre en Windows, pero puedes usarlo desde macOS o Linux: Iskandar corre en Windows junto a la DLL y tú te conectas con `--url`.

Lo más corto es `iskandar remoto`, que necesita el servidor OpenSSH activo en Windows. Describe el equipo una vez en `~/.config/iskandar/remotos.toml`:

```toml
[win]
host = "192.168.1.65"
usuario = "usuario de Windows"
ejecutable = 'C:\Iskandar\iskandar.exe'
config = 'C:\Iskandar\iskandar.toml'
```

```bash
iskandar remoto win
```

Pide en tu equipo la contraseña de la base, arranca el servidor en Windows con un token de un solo uso y abre la TUI por SSH. Al salir, el servidor termina. La contraseña y el token no se escriben en ningún disco. Deja `password` fuera del `iskandar.toml` de Windows.

Para scripts, o para dejar el servidor corriendo, hazlo por pasos. En Windows, con `ISKANDAR_API_TOKEN` definido con un valor largo y aleatorio:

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

`--url` también funciona con `test`, `audit` y `schema` (excepto `--valores` y `--muestra`), y puede darse en `ISKANDAR_URL`. Iskandar no cifra el tráfico: sin túnel ni VPN, el token y los datos del ERP son visibles en la red. Por eso `serve` solo escucha en `127.0.0.1`; para abrirlo a la red hay que pedirlo con `--host 0.0.0.0`.

Para no dejar secretos en Windows, `serve --secretos-stdin` los recibe por la entrada estándar: líneas `ISKANDAR_API_TOKEN=...` e `ISKANDAR_MICROSIP_PASSWORD=...` y una línea vacía al final. El servidor termina cuando esa entrada se cierra.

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
