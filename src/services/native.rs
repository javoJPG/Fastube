//! Lo que `iced` no ofrece y hay que pedir directamente a Windows.
//!
//! El vídeo se dibuja en una ventana hija de la de Fastube: `mpv` la recibe con
//! `--wid` y ajusta su tamaño al de ella. Todo lo que dibuja `iced` queda debajo.

#![allow(unsafe_code)]

use std::ptr::null;

use iced::Rectangle;
use iced::window::Window;
use iced::window::raw_window_handle::RawWindowHandle;
use windows_sys::Win32::Foundation::{HWND, LocalFree};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::System::SystemServices::SS_BLACKRECT;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GW_CHILD, GetWindow, HWND_TOP, SW_HIDE, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};

/// La ventana hija. Windows la destruye junto con la de Fastube.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host(isize);

impl Host {
    /// Una que no existe: Windows ignora lo que se le pida.
    #[cfg(test)]
    pub const TEST: Self = Self(1);

    /// Para `--wid`.
    pub fn id(self) -> isize {
        self.0
    }

    fn hwnd(self) -> HWND {
        self.0 as HWND
    }

    /// Crea la ventana hija, oculta y negra.
    pub fn create(parent: &dyn Window) -> Option<Self> {
        let parent = handle(parent)?;
        let class = wide("STATIC");
        // SAFETY: `parent` es una ventana de este hilo que sigue abierta, y
        // `class` termina en cero y vive hasta que acaba la llamada.
        let host = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | SS_BLACKRECT,
                0,
                0,
                16,
                9,
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                null(),
            )
        };
        (!host.is_null()).then_some(Self(host as isize))
    }

    /// La coloca y la muestra. `area` va en las unidades de `iced`, y `zoom` es
    /// el aumento elegido en Estilos. `mouse` decide si el ratón es para `mpv` o
    /// para Fastube, que está debajo.
    ///
    /// `mpv` desactiva su ventana al crearla dentro de otra, así que si nadie la
    /// activa no recibe ningún clic.
    pub fn place(self, parent: &dyn Window, area: Rectangle, zoom: f32, mouse: bool) {
        let Some(parent) = handle(parent) else { return };
        // SAFETY: con una ventana que ya no exista, estas funciones solo fallan.
        unsafe {
            EnableWindow(self.hwnd(), mouse.into());
            let player = GetWindow(self.hwnd(), GW_CHILD);
            if !player.is_null() {
                EnableWindow(player, mouse.into());
            }
            let scale = GetDpiForWindow(parent) as f32 / 96.0 * zoom;
            let pixels = |value: f32| (value * scale).round() as i32;
            let (x, y) = (pixels(area.x), pixels(area.y));
            SetWindowPos(
                self.hwnd(),
                HWND_TOP,
                x,
                y,
                (pixels(area.x + area.width) - x).max(1),
                (pixels(area.y + area.height) - y).max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn hide(self) {
        // SAFETY: como en `place`.
        unsafe { ShowWindow(self.hwnd(), SW_HIDE) };
    }
}

/// Devuelve el teclado a Fastube después de pulsar en el vídeo.
pub fn take_focus(window: &dyn Window) {
    if let Some(window) = handle(window) {
        // SAFETY: como en `Host::place`.
        unsafe { SetFocus(window) };
    }
}

/// Abre la dirección en el navegador del usuario.
pub fn open_in_browser(url: &str) {
    debug_assert!(url.starts_with("https://"));
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: las dos cadenas terminan en cero y viven hasta que acaba la llamada.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
}

/// Cifra con la clave del usuario de Windows: en otra cuenta u otro equipo no se
/// puede leer.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, true)
}

/// Deshace [`protect`].
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, false)
}

fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().ok()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let quiet = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: `input` describe `data`, que no se modifica y vive hasta el final.
    // Si la llamada acaba bien, `output` es memoria de Windows de ese tamaño, que
    // se copia y se libera una sola vez.
    unsafe {
        let done = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), quiet, &mut output)
        } else {
            let nothing = std::ptr::null_mut();
            CryptUnprotectData(&input, nothing, null(), null(), null(), quiet, &mut output)
        };
        if done == 0 || output.pbData.is_null() {
            return None;
        }
        let copy = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(copy)
    }
}

fn handle(window: &dyn Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cifra_y_descifra() {
        let secret = protect(b"secreto").unwrap();
        assert!(!secret.windows(7).any(|part| part == b"secreto"));
        assert_eq!(unprotect(&secret).unwrap(), b"secreto");
        assert_eq!(unprotect(b"otra cosa"), None);
    }
}
