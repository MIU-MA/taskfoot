//! The landing page draws only on a state change. A software Direct2D surface
//! and DirectWrite live on the window thread. No GPU process or frame timer.
use std::collections::HashMap;
use tao::{platform::windows::WindowExtWindows, window::Window};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
    },
    core::{Interface, Result, w},
};
use windows_numerics::Vector2;

pub type Color = u32;
pub type Box2 = [f32; 4];
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

fn rect([x, y, w, h]: Box2) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn color(rgb: Color) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((rgb >> shift) & 255) as f32 / 255.;
    D2D1_COLOR_F {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.,
    }
}
pub fn contains([x, y, w, h]: Box2, (px, py): (f32, f32)) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

pub struct Canvas {
    device: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    formats: HashMap<(u8, bool, Align), IDWriteTextFormat>,
}
impl Canvas {
    fn target() -> D2D1_RENDER_TARGET_PROPERTIES {
        D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            ..Default::default()
        }
    }
    pub fn window(window: &Window) -> Result<Self> {
        let size = window.inner_size();
        let props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: HWND(window.hwnd() as _),
            pixelSize: D2D_SIZE_U {
                width: size.width.max(1),
                height: size.height.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        // SAFETY: single-thread factory. This canvas stays on the window
        // thread and is dropped before the underlying window is destroyed.
        let device = unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            factory.CreateHwndRenderTarget(&Self::target(), &props)?
        };
        Self::new(device.into())
    }
    fn new(device: ID2D1RenderTarget) -> Result<Self> {
        // SAFETY: opaque BGRA target. All objects are owned by this canvas.
        unsafe {
            let brush = device.CreateSolidColorBrush(&color(0), None)?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                device,
                brush,
                write,
                formats: HashMap::new(),
            })
        }
    }
    pub fn paint<T>(
        &mut self,
        window: &Window,
        draw: impl FnOnce(&mut Self, f32, f32) -> T,
    ) -> Result<T> {
        let size = window.inner_size();
        let pixels = D2D_SIZE_U {
            width: size.width,
            height: size.height,
        };
        // SAFETY: the render target reuses one surface across redraws.
        // Reallocate only on a real client size change.
        unsafe {
            if self.device.GetPixelSize() != pixels {
                self.device
                    .cast::<ID2D1HwndRenderTarget>()?
                    .Resize(&pixels)?;
            }
        }
        self.render(size.width, size.height, window.scale_factor() as f32, draw)
    }
    #[cfg(feature = "workbench-check")]
    pub(super) fn offscreen() -> Result<Self> {
        // SAFETY: only used on synthetic test images, never on a user window.
        let target = unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            factory.CreateDCRenderTarget(&Self::target())?
        };
        Self::new(target.into())
    }
    #[cfg(feature = "workbench-check")]
    pub(super) fn frame<T>(
        &mut self,
        dc: windows::Win32::Graphics::Gdi::HDC,
        width: u32,
        height: u32,
        scale: f32,
        draw: impl FnOnce(&mut Self, f32, f32) -> T,
    ) -> Result<T> {
        let bounds = windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        // SAFETY: the test's synthetic memory DC stays valid through EndDraw.
        unsafe {
            self.device
                .cast::<ID2D1DCRenderTarget>()?
                .BindDC(dc, &bounds)?;
        }
        self.render(width, height, scale, draw)
    }
    fn render<T>(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        draw: impl FnOnce(&mut Self, f32, f32) -> T,
    ) -> Result<T> {
        // SAFETY: all layout and hit testing uses logical DIPs.
        unsafe {
            self.device.SetDpi(96. * scale, 96. * scale);
            self.device.BeginDraw();
            let value = draw(self, width as f32 / scale, height as f32 / scale);
            self.device.EndDraw(None, None)?;
            Ok(value)
        }
    }
    pub fn clear(&self, c: Color) {
        // SAFETY: all calls below draw to a bound DC between Begin/EndDraw.
        unsafe { self.device.Clear(Some(&color(c))) }
    }
    fn ink(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c)) };
        &self.brush
    }
    pub fn fill(&self, area: Box2, radius: f32, c: Color) {
        if area[2] <= 0. || area[3] <= 0. {
            return;
        }
        unsafe {
            if radius == 0. {
                self.device.FillRectangle(&rect(area), self.ink(c));
            } else {
                self.device.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(area),
                        radiusX: radius,
                        radiusY: radius,
                    },
                    self.ink(c),
                );
            }
        }
    }
    pub fn border(&self, area: Box2, radius: f32, c: Color, thickness: f32) {
        unsafe {
            self.device.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(area),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.ink(c),
                thickness,
                None,
            )
        }
    }
    pub fn line(&self, from: (f32, f32), to: (f32, f32), c: Color, width: f32) {
        let v = |(x, y)| Vector2 { X: x, Y: y };
        unsafe {
            self.device
                .DrawLine(v(from), v(to), self.ink(c), width, None)
        }
    }
    pub fn dot(&self, x: f32, y: f32, r: f32, c: Color) {
        unsafe {
            self.device.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: r,
                    radiusY: r,
                },
                self.ink(c),
            )
        }
    }
    fn font(&self, size: u8, bold: bool, align: Align) -> Result<IDWriteTextFormat> {
        // DirectWrite chooses the local UI fallback for CJK and symbols.
        unsafe {
            let format = self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                if bold {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                w!("zh-CN"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetTextAlignment(match align {
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            })?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let ellipsis = self.write.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &ellipsis,
            )?;
            Ok(format)
        }
    }
    pub fn text(&mut self, area: Box2, word: &str, size: u8, bold: bool, c: Color, align: Align) {
        if area[2] <= 0. || word.is_empty() {
            return;
        }
        let key = (size, bold, align);
        if !self.formats.contains_key(&key) {
            let Ok(f) = self.font(size, bold, align) else {
                return;
            };
            self.formats.insert(key, f);
        }
        let chars: Vec<u16> = word.encode_utf16().collect();
        // SAFETY: DrawText receives an explicit string length. Text is
        // clipped to its cell and can never cover adjacent action buttons.
        unsafe {
            self.device.DrawText(
                &chars,
                &self.formats[&key],
                &rect(area),
                self.ink(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        }
    }
}
