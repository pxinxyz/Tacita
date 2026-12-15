use tacita::{
    context::Context,
    input::{InputState, Key, KeyEvent},
};
use winit::{
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

#[derive(Default)]
pub struct Input {
    pub mouse_pos: [f32; 2],
    pub mouse_pos_physical: [f64; 2],
    pub mouse_down: [bool; 5],
    pub keys: Vec<KeyEvent>,
    pub wheel: f32,
    pub cursor_inside: bool,
    pub ime_active: bool,
    pub ime_composing: bool,
    pub ime_owner: Option<tacita::id::Id>,
}

impl Input {
    pub fn state(&self, viewport_size: [f32; 2]) -> InputState<'_> {
        InputState {
            mouse_pos: self.mouse_pos,
            mouse_down: self.mouse_down,
            mouse_wheel: self.wheel,
            keys: &self.keys,
            viewport_size,
        }
    }
    pub fn end_frame(&mut self) {
        self.keys.clear();
        self.wheel = 0.;
    }
    pub fn handle(&mut self, event: &WindowEvent, ctx: &mut Context, scale: f32) {
        let scale = if scale.is_finite() && scale > 0. {
            scale
        } else {
            1.
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_pos_physical = [position.x, position.y];
                self.mouse_pos = [position.x as f32 / scale, position.y as f32 / scale];
                self.cursor_inside = true;
            }
            WindowEvent::CursorEntered { .. } => {
                self.cursor_inside = true;
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor_inside = false;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let index = match button {
                    MouseButton::Left => Some(0),
                    MouseButton::Right => Some(1),
                    MouseButton::Middle => Some(2),
                    MouseButton::Back => Some(3),
                    MouseButton::Forward => Some(4),
                    _ => None,
                };
                if let Some(i) = index {
                    self.mouse_down[i] = *state == ElementState::Pressed;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.wheel += match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 38.0,
                };
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let key = match code {
                        KeyCode::Backspace => Some(Key::Backspace),
                        KeyCode::Delete => Some(Key::Delete),
                        KeyCode::ArrowLeft => Some(Key::Left),
                        KeyCode::ArrowUp => Some(Key::Up),
                        KeyCode::ArrowRight => Some(Key::Right),
                        KeyCode::ArrowDown => Some(Key::Down),
                        KeyCode::Home => Some(Key::Home),
                        KeyCode::End => Some(Key::End),
                        KeyCode::Enter | KeyCode::NumpadEnter => Some(Key::Enter),
                        KeyCode::Escape => Some(Key::Escape),
                        KeyCode::Insert => Some(Key::Insert),
                        KeyCode::KeyA => Some(Key::A),
                        KeyCode::KeyB => Some(Key::B),
                        KeyCode::KeyC => Some(Key::C),
                        KeyCode::KeyD => Some(Key::D),
                        KeyCode::KeyE => Some(Key::E),
                        KeyCode::KeyF => Some(Key::F),
                        KeyCode::KeyG => Some(Key::G),
                        KeyCode::KeyH => Some(Key::H),
                        KeyCode::KeyI => Some(Key::I),
                        KeyCode::KeyJ => Some(Key::J),
                        KeyCode::KeyK => Some(Key::K),
                        KeyCode::KeyL => Some(Key::L),
                        KeyCode::KeyM => Some(Key::M),
                        KeyCode::KeyN => Some(Key::N),
                        KeyCode::KeyO => Some(Key::O),
                        KeyCode::KeyP => Some(Key::P),
                        KeyCode::KeyQ => Some(Key::Q),
                        KeyCode::KeyR => Some(Key::R),
                        KeyCode::KeyS => Some(Key::S),
                        KeyCode::KeyT => Some(Key::T),
                        KeyCode::KeyU => Some(Key::U),
                        KeyCode::KeyV => Some(Key::V),
                        KeyCode::KeyW => Some(Key::W),
                        KeyCode::KeyX => Some(Key::X),
                        KeyCode::KeyY => Some(Key::Y),
                        KeyCode::KeyZ => Some(Key::Z),
                        KeyCode::Digit0 => Some(Key::Num0),
                        KeyCode::Digit1 => Some(Key::Num1),
                        KeyCode::Digit2 => Some(Key::Num2),
                        KeyCode::Digit3 => Some(Key::Num3),
                        KeyCode::Digit4 => Some(Key::Num4),
                        KeyCode::Digit5 => Some(Key::Num5),
                        KeyCode::Digit6 => Some(Key::Num6),
                        KeyCode::Digit7 => Some(Key::Num7),
                        KeyCode::Digit8 => Some(Key::Num8),
                        KeyCode::Digit9 => Some(Key::Num9),
                        KeyCode::F1 => Some(Key::F1),
                        KeyCode::F2 => Some(Key::F2),
                        KeyCode::F3 => Some(Key::F3),
                        KeyCode::F4 => Some(Key::F4),
                        KeyCode::F5 => Some(Key::F5),
                        KeyCode::F6 => Some(Key::F6),
                        KeyCode::F7 => Some(Key::F7),
                        KeyCode::F8 => Some(Key::F8),
                        KeyCode::F9 => Some(Key::F9),
                        KeyCode::F10 => Some(Key::F10),
                        KeyCode::F11 => Some(Key::F11),
                        KeyCode::F12 => Some(Key::F12),
                        KeyCode::Space => Some(Key::Space),
                        KeyCode::Tab => Some(Key::Tab),
                        KeyCode::ShiftLeft | KeyCode::ShiftRight => Some(Key::Shift),
                        KeyCode::ControlLeft | KeyCode::ControlRight => Some(Key::Ctrl),
                        KeyCode::AltLeft | KeyCode::AltRight => Some(Key::Alt),
                        _ => None,
                    };
                    if let Some(key) = key {
                        self.keys.push(match event.state {
                            ElementState::Pressed => KeyEvent::Press(key),
                            ElementState::Released => KeyEvent::Release(key),
                        });
                    }
                }
                if event.state == ElementState::Pressed && !self.ime_composing {
                    if let Some(text) = &event.text {
                        self.keys.extend(text.chars().map(KeyEvent::Char));
                    }
                }
            }
            WindowEvent::Ime(event) => {
                use tacita::editing::TextEventKind;
                use winit::event::Ime;
                match event {
                    Ime::Enabled => self.ime_active = true,
                    Ime::Preedit(text, cursor) => {
                        if self.ime_owner.is_none() || !self.ime_composing && !text.is_empty() {
                            self.ime_owner = ctx.text_caret().map(|c| c.owner);
                        }
                        self.ime_composing = !text.is_empty();
                        if let Some(owner) = self.ime_owner {
                            let (a, b) = cursor.unwrap_or((text.len(), text.len()));
                            if let Err(error) = ctx.submit_text_event(
                                owner,
                                if text.is_empty() {
                                    TextEventKind::Cancel
                                } else if cursor.is_none() {
                                    TextEventKind::PreeditHidden
                                } else {
                                    TextEventKind::Preedit
                                },
                                text,
                                a..b,
                            ) {
                                eprintln!("[demo] preedit rejected: {error:?}");
                            }
                        }
                    }
                    Ime::Commit(text) => {
                        let owner = self
                            .ime_owner
                            .take()
                            .or_else(|| ctx.text_caret().map(|c| c.owner));
                        self.ime_composing = false;
                        if let Some(owner) = owner {
                            if let Err(error) =
                                ctx.submit_text_event(owner, TextEventKind::Commit, text, 0..0)
                            {
                                eprintln!("[demo] IME commit rejected: {error:?}");
                            }
                        }
                    }
                    Ime::Disabled => {
                        self.ime_active = false;
                        self.ime_composing = false;
                        if let Some(owner) = self.ime_owner.take() {
                            let _ = ctx.submit_text_event(owner, TextEventKind::Cancel, "", 0..0);
                        }
                    }
                }
            }

            WindowEvent::ScaleFactorChanged { scale_factor, .. } if *scale_factor > 0. => {
                self.mouse_pos = self.mouse_pos_physical.map(|v| (v / *scale_factor) as f32);
            }
            WindowEvent::Focused(false) => {
                self.mouse_down.fill(false);
                self.end_frame();
                self.ime_composing = false;
                if let Some(owner) = self.ime_owner.take() {
                    let _ = ctx.submit_text_event(
                        owner,
                        tacita::editing::TextEventKind::Cancel,
                        "",
                        0..0,
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(feature = "wgpu")]
pub struct WindowSurface(pub std::sync::Arc<winit::window::Window>);

#[cfg(feature = "wgpu")]
impl tacita_wgpu::SurfaceSource for WindowSurface {
    fn surface(
        &self,
        instance: &tacita_wgpu::wgpu::Instance,
    ) -> Result<tacita_wgpu::wgpu::Surface<'static>, tacita_wgpu::wgpu::CreateSurfaceError> {
        instance.create_surface(self.0.clone())
    }
    fn metrics(&self) -> tacita::display::DisplayMetrics {
        let size = self.0.inner_size();
        tacita::display::DisplayMetrics {
            physical_size: [size.width, size.height],
            scale: self.0.scale_factor() as f32,
        }
    }
    fn pre_present_notify(&self) {
        self.0.pre_present_notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointer_scales_and_focus_loss_clears_transient_input() {
        let mut ctx =
            Context::new(include_bytes!("../../../core/tests/assets/DejaVuSans.ttf")).unwrap();
        let mut input = Input::default();
        input.handle(
            &WindowEvent::CursorMoved {
                device_id: winit::event::DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(150., 75.),
            },
            &mut ctx,
            1.5,
        );
        assert_eq!(input.state([400.; 2]).mouse_pos, [100., 50.]);
        input.mouse_down[0] = true;
        input.wheel = 2.;
        input.handle(&WindowEvent::Focused(false), &mut ctx, 1.5);
        assert!(!input.mouse_down[0]);
        assert_eq!(input.wheel, 0.);
    }
}
