//! # iskandar-microsip
//!
//! Provider para Microsip, ERP mexicano muy extendido en PyMEs de
//! México y Centroamérica. La integración es vía `ApiMicrosip.dll`
//! (sin API pública), que internamente conecta a Firebird 3.0.
//!
//! Solo compila la integración real en Windows — la DLL es Win32. En
//! otras plataformas el crate expone únicamente la configuración, para
//! que el workspace siga compilando en CI multiplataforma. Las pruebas sí
//! compilan todo en cualquier plataforma: los mapeos no necesitan la DLL.

pub mod models;

#[cfg(any(windows, test))]
mod texto;

#[cfg(any(windows, test))]
pub mod articulos;
#[cfg(any(windows, test))]
pub mod clientes;
#[cfg(any(windows, test))]
pub mod cxc;
#[cfg(any(windows, test))]
pub mod dll;
#[cfg(any(windows, test))]
pub mod provider;
#[cfg(any(windows, test))]
pub mod security;

pub use models::MicrosipConfig;
#[cfg(any(windows, test))]
pub use provider::MicrosipProvider;
