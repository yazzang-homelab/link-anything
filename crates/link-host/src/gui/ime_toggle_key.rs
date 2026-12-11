//! Native 한/영 (Hangul/English) toggle key tap.
//!
//! winit reports the Korean IME toggle key in shapes egui-winit cannot translate: on Linux the
//! xkb keysym `Hangul` (no winit `NamedKey`, so `Unidentified(Xkb(0xff31))`) on a right-Alt or
//! dedicated key, `KeyCode::Lang1` for the dedicated key, and `NamedKey::HangulMode` on Windows
//! Korean layouts. egui-winit drops every one of those events, so the remote canvas never saw the
//! key. This wrapper rewrites them into [`IME_TOGGLE_SENTINEL`] before egui-winit translates the
//! event, which keeps the toggle in order with the surrounding keystrokes.

use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, KeyCode, NamedKey, NativeKey, PhysicalKey};
use winit::window::WindowId;

/// egui key the native layer substitutes for the 한/영 key. No mainstream keyboard has a physical
/// F35 key; the remote canvas turns it into an `ImeToggle` instead of forwarding a key code.
pub(crate) const IME_TOGGLE_SENTINEL: egui::Key = egui::Key::F35;

/// xkb keysym `Hangul` (`XK_Hangul`).
const XKB_KEYSYM_HANGUL: u32 = 0xff31;

pub(crate) fn is_ime_toggle_key(logical: &Key, physical: PhysicalKey) -> bool {
    matches!(
        logical,
        Key::Named(NamedKey::HangulMode) | Key::Unidentified(NativeKey::Xkb(XKB_KEYSYM_HANGUL))
    ) || physical == PhysicalKey::Code(KeyCode::Lang1)
}

/// Forwards every winit callback to `inner`, rewriting 한/영 key events into the sentinel key.
pub(crate) struct ImeToggleKeyTap<A> {
    inner: A,
}

impl<A> ImeToggleKeyTap<A> {
    pub(crate) fn new(inner: A) -> Self {
        Self { inner }
    }
}

impl<T: 'static, A: ApplicationHandler<T>> ApplicationHandler<T> for ImeToggleKeyTap<A> {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.resumed(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: T) {
        self.inner.user_event(event_loop, event);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        mut event: WindowEvent,
    ) {
        if let WindowEvent::KeyboardInput { event: key, .. } = &mut event {
            if is_ime_toggle_key(&key.logical_key, key.physical_key) {
                key.logical_key = Key::Named(NamedKey::F35);
                key.physical_key = PhysicalKey::Code(KeyCode::F35);
                key.text = None;
            }
        }
        self.inner.window_event(event_loop, window_id, event);
    }

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        device_id: DeviceId,
        event: DeviceEvent,
    ) {
        self.inner.device_event(event_loop, device_id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.about_to_wait(event_loop);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.exiting(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.memory_warning(event_loop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_hangul_key_shapes_from_every_platform() {
        // Linux xkb: right Alt or the dedicated key mapped to keysym `Hangul`.
        assert!(is_ime_toggle_key(
            &Key::Unidentified(NativeKey::Xkb(XKB_KEYSYM_HANGUL)),
            PhysicalKey::Code(KeyCode::AltRight),
        ));
        // Dedicated 한/영 key (evdev KEY_HANGEUL / Windows scancode 0xE0F2 / macOS Lang1).
        assert!(is_ime_toggle_key(
            &Key::Unidentified(NativeKey::Unidentified),
            PhysicalKey::Code(KeyCode::Lang1),
        ));
        // Windows Korean layout: right Alt reports VK_HANGUL.
        assert!(is_ime_toggle_key(
            &Key::Named(NamedKey::HangulMode),
            PhysicalKey::Code(KeyCode::AltRight),
        ));
    }

    #[test]
    fn plain_right_alt_and_other_unidentified_keys_are_not_ime_toggles() {
        assert!(!is_ime_toggle_key(
            &Key::Named(NamedKey::Alt),
            PhysicalKey::Code(KeyCode::AltRight),
        ));
        assert!(!is_ime_toggle_key(
            &Key::Named(NamedKey::AltGraph),
            PhysicalKey::Code(KeyCode::AltRight),
        ));
        // xkb `Hangul_Hanja` (0xff34) is the 한자 key, not the toggle.
        assert!(!is_ime_toggle_key(
            &Key::Unidentified(NativeKey::Xkb(0xff34)),
            PhysicalKey::Code(KeyCode::ControlRight),
        ));
        assert!(!is_ime_toggle_key(
            &Key::Named(NamedKey::F35),
            PhysicalKey::Code(KeyCode::F35),
        ));
    }
}
