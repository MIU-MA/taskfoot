//! A single Win32 paint pass. Shapes use GDI+ and native fonts use GDI.
//! Release the Graphics object before drawing text to its HDC. The bitmap
//! exists only during painting; a quiet window has no animation loop.
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{RECT, SIZE},
        Graphics::{Gdi::*, GdiPlus::*},
    },
    core::w,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub const fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn end(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.end() && y < self.bottom()
    }
    pub fn inset(self, n: i32) -> Self {
        r(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
    pub fn at(self, x: i32, y: i32, w: i32, h: i32) -> Self {
        r(self.x + x, self.y + y, w, h)
    }
    pub fn pixels(self, dpi: u32) -> RECT {
        RECT {
            left: px(self.x, dpi),
            top: px(self.y, dpi),
            right: px(self.end(), dpi),
            bottom: px(self.bottom(), dpi),
        }
    }
}

pub unsafe fn control_colors(dc: HDC, theme: Theme, background: Color, text: Color) -> HBRUSH {
    // SAFETY: called for a DC supplied by WM_CTLCOLOR*. Windows owns
    // DC_BRUSH; its color is local to this device context.
    unsafe {
        SetBkColor(dc, background.bgr(theme));
        SetTextColor(dc, text.bgr(theme));
        SetDCBrushColor(dc, background.bgr(theme));
        GetStockObject(DC_BRUSH) as HBRUSH
    }
}
pub fn px(n: i32, dpi: u32) -> i32 {
    ((n as f64 * dpi as f64) / 96.).round() as i32
}
pub fn dip(n: i32, dpi: u32) -> i32 {
    ((n as f64 * 96.) / dpi.max(1) as f64).round() as i32
}
/// A token carries both palettes. Choose the RGB value only where GDI or
/// GDI+ consumes it, so a switch cannot leave a mix of old and new colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}
impl Theme {
    pub fn other(self) -> Self {
        if self == Self::Dark {
            Self::Light
        } else {
            Self::Dark
        }
    }
    pub fn caption(self, window: windows_sys::Win32::Foundation::HWND) {
        use windows_sys::Win32::Graphics::Dwm::*;
        // SAFETY: these attributes accept a BOOL or COLORREF by value
        // through a four-byte input buffer. The OS can ignore them.
        for (attr, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(self == Self::Dark)),
            (DWMWA_CAPTION_COLOR, PAPER.bgr(self)),
            (DWMWA_TEXT_COLOR, TEXT.bgr(self)),
        ] {
            unsafe {
                DwmSetWindowAttribute(window, attr as u32, (&value as *const u32).cast(), 4);
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(u32, u32);
impl Color {
    pub fn rgb(self, theme: Theme) -> u32 {
        match theme {
            Theme::Dark => self.0,
            Theme::Light => self.1,
        }
    }
    pub fn bgr(self, theme: Theme) -> u32 {
        let c = self.rgb(theme);
        (c & 0xff00) | ((c & 255) << 16) | ((c >> 16) & 255)
    }
}

pub const BACK: Color = Color(0x0f1318, 0xf5f7fa);
pub const PAPER: Color = Color(0x161b22, 0xffffff);
pub const WELL: Color = Color(0x1c222c, 0xf1f5f9);
pub const INK: Color = Color(0xf3f6fa, 0x111c24);
pub const TEXT: Color = Color(0xd8e0ea, 0x293745);
pub const DIM: Color = Color(0x9aa7b8, 0x566575);
pub const SUB: Color = Color(0x7c8b9e, 0x6c7b8c);
pub const LINE: Color = Color(0x252d38, 0xe2e8f0);
pub const EDGE: Color = Color(0x323d4c, 0xcfd9e3);
pub const FAINT: Color = Color(0x212832, 0xe8edf3);
pub const HOVER: Color = Color(0x1d2530, 0xf1f5f9);
pub const FILL: Color = Color(0x6e7f96, 0x94a3b8);
pub const TEAL: Color = Color(0x4be0be, 0x0a806b);
pub const DEEP: Color = Color(0x74ebd0, 0x076454);
pub const TINT: Color = Color(0x152d2b, 0xe6f7f3);
pub const ON_TEAL: Color = Color(0x09211d, 0xffffff);
pub const MINT: Color = Color(0x193834, 0xd8f3ec);
pub const SEA: Color = Color(0x4be0be, 0x109c84);
pub const AMBER: Color = Color(0xf5bf73, 0xa85512);
pub const GOLD: Color = Color(0xf0b868, 0xd98a2b);
pub const SAND: Color = Color(0x2d2419, 0xfff3e0);
pub const RED: Color = Color(0xfb8b8b, 0xbe2b3d);
pub const ROSE: Color = Color(0x331d21, 0xfdecee);
pub const LILAC: Color = Color(0x98abff, 0x5752cc);
pub const LAVENDER: Color = Color(0x1f243b, 0xeeeffe);
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub struct Imaging(usize);
impl Imaging {
    pub fn start() -> Option<Self> {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..Default::default()
        };
        // SAFETY: initialized once on the UI thread, before the first paint.
        (unsafe { GdiplusStartup(&mut token, &input, null_mut()) } == 0).then_some(Self(token))
    }
}
impl Drop for Imaging {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { GdiplusShutdown(self.0) }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Ui,
    Bold,
    Number,
    Brand,
    Mono,
}
#[derive(Default)]
pub struct Fonts {
    dpi: u32,
    handles: HashMap<(i32, Face), HFONT>,
}
impl Fonts {
    pub fn new(dpi: u32) -> Self {
        Self {
            dpi,
            handles: HashMap::new(),
        }
    }
    pub fn get(&mut self, size: i32, face: Face) -> HFONT {
        let height = -px(size, self.dpi);
        *self.handles.entry((size, face)).or_insert_with(|| {
            let (family, weight) = match face {
                Face::Ui => (w!("Microsoft YaHei UI"), 400),
                Face::Bold => (w!("Microsoft YaHei UI"), 700),
                Face::Number => (w!("Segoe UI Semibold"), 600),
                Face::Brand => (w!("Segoe UI"), 700),
                Face::Mono => (w!("Cascadia Mono"), 400),
            };
            unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    family,
                )
            }
        })
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for f in self.handles.values() {
            unsafe {
                DeleteObject(*f);
            }
        }
    }
}

struct Label {
    area: Rect,
    text: String,
    size: i32,
    face: Face,
    color: Color,
    align: u32,
    filename: bool,
}
pub struct Canvas {
    pub theme: Theme,
    g: *mut GpGraphics,
    scale: f32,
    labels: Vec<Label>,
}

/// Keep both ends of a location name, including common extensions, at
/// the current DPI. Only split at Unicode scalar boundaries. Never pass
/// the shortened presentation to the scanner, the clipboard or evidence.
pub(super) fn fit_name(name: &str, fits: impl Fn(&[u16]) -> bool) -> Vec<u16> {
    let full = wide(name);
    if fits(&full[..full.len() - 1]) {
        return full;
    }
    let offsets: Vec<_> = name
        .char_indices()
        .map(|(i, _)| i)
        .chain([name.len()])
        .collect();
    let mut high = offsets.len() - 1;
    let mut low = 0;
    let mut best = wide("…");
    while low + 1 < high {
        let keep = (low + high) / 2;
        let tail = keep.div_ceil(2).min(14);
        let head = offsets[keep - tail];
        let suffix = offsets[offsets.len() - 1 - tail];
        let candidate = wide(&format!("{}…{}", &name[..head], &name[suffix..]));
        if fits(&candidate[..candidate.len() - 1]) {
            low = keep;
            best = candidate;
        } else {
            high = keep;
        }
    }
    best
}

impl Canvas {
    /// Use a single scratch bitmap, even at high DPI. Painting in strips caps
    /// a 32-bit compatible bitmap at ~2 MiB. Do not retain a surface when idle.
    pub fn paint(
        output: HDC,
        dirty: RECT,
        fonts: &mut Fonts,
        theme: Theme,
        mut scene: impl FnMut(&mut Canvas),
    ) {
        let width = dirty.right - dirty.left;
        let height = dirty.bottom - dirty.top;
        if width <= 0 || height <= 0 || output.is_null() {
            return;
        }
        let band = height.min((524_288 / width).max(1));
        // SAFETY: this thread owns the scratch objects. Each selected object
        // is deselected before deletion. The caller's DC is never released.
        unsafe {
            let mem = CreateCompatibleDC(output);
            let bmp = if mem.is_null() {
                null_mut()
            } else {
                CreateCompatibleBitmap(output, width, band)
            };
            let old = if bmp.is_null() {
                null_mut()
            } else {
                SelectObject(mem, bmp)
            };
            if old.is_null() {
                let mut bounds = RECT::default();
                GetClipBox(output, &mut bounds);
                // Fall back to the already clipped target if out of GDI resources.
                Self::draw_band(output, 0, 0, bounds.bottom, fonts, theme, &mut scene);
            } else {
                let mut top = dirty.top;
                while top < dirty.bottom {
                    let n = band.min(dirty.bottom - top);
                    if Self::draw_band(mem, dirty.left, top, n, fonts, theme, &mut scene) {
                        BitBlt(output, dirty.left, top, width, n, mem, 0, 0, SRCCOPY);
                    }
                    top += n;
                }
                SelectObject(mem, old);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
        }
    }
    fn draw_band(
        dc: HDC,
        x: i32,
        y: i32,
        height: i32,
        fonts: &mut Fonts,
        theme: Theme,
        scene: &mut impl FnMut(&mut Canvas),
    ) -> bool {
        unsafe {
            let mut g = null_mut();
            if GdipCreateFromHDC(dc, &mut g) != 0 {
                return false;
            }
            GdipSetPageUnit(g, UnitPixel);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipGraphicsClear(g, 0xff000000 | BACK.rgb(theme));
            GdipTranslateWorldTransform(g, -(x as f32), -(y as f32), MatrixOrderAppend);
            let mut c = Self {
                theme,
                g,
                scale: fonts.dpi as f32 / 96.,
                labels: Vec::with_capacity(96),
            };
            scene(&mut c);
            GdipDeleteGraphics(g);
            let mark = SaveDC(dc);
            if mark == 0 {
                return false;
            }
            SetBkMode(dc, TRANSPARENT as i32);
            for label in c.labels {
                let mut rect = label.area.pixels(fonts.dpi);
                if rect.bottom <= y || rect.top >= y + height {
                    continue;
                }
                OffsetRect(&mut rect, -x, -y);
                let font = fonts.get(label.size, label.face);
                SelectObject(dc, font);
                let data = if label.filename {
                    fit_name(&label.text, |text| {
                        let mut measured = SIZE::default();
                        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut measured)
                            != 0
                            && measured.cx + 2 <= rect.right - rect.left
                    })
                } else {
                    wide(&label.text)
                };
                SetTextColor(dc, label.color.bgr(theme));
                DrawTextW(
                    dc,
                    data.as_ptr(),
                    (data.len() - 1) as i32,
                    &mut rect,
                    DT_NOPREFIX | label.align,
                );
            }
            RestoreDC(dc, mark);
            true
        }
    }
    fn add(
        &mut self,
        area: Rect,
        text: impl Into<String>,
        size: i32,
        face: Face,
        color: Color,
        align: u32,
    ) {
        if area.w > 0 && area.h > 0 {
            self.labels.push(Label {
                area,
                text: text.into(),
                size,
                face,
                color,
                align,
                filename: false,
            });
        }
    }
    pub fn filename(&mut self, area: Rect, text: &str, face: Face) {
        if area.w > 0 && area.h > 0 {
            self.labels.push(Label {
                area,
                text: text.to_owned(),
                size: 14,
                face,
                color: INK,
                align: DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                filename: true,
            });
        }
    }
    pub fn text(
        &mut self,
        area: Rect,
        text: impl Into<String>,
        size: i32,
        face: Face,
        color: Color,
    ) {
        self.add(
            area,
            text,
            size,
            face,
            color,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    pub fn center(
        &mut self,
        area: Rect,
        text: impl Into<String>,
        size: i32,
        face: Face,
        color: Color,
    ) {
        self.add(
            area,
            text,
            size,
            face,
            color,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    pub fn right(
        &mut self,
        area: Rect,
        text: impl Into<String>,
        size: i32,
        face: Face,
        color: Color,
    ) {
        self.add(
            area,
            text,
            size,
            face,
            color,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    pub fn wrap(&mut self, area: Rect, text: impl Into<String>, size: i32, color: Color) {
        self.add(
            area,
            text,
            size,
            Face::Ui,
            color,
            DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL,
        );
    }
    fn argb(&self, color: Color, alpha: u8) -> u32 {
        (u32::from(alpha) << 24) | color.rgb(self.theme)
    }
    fn brush_alpha(&self, color: Color, alpha: u8) -> *mut GpBrush {
        let mut b = null_mut();
        unsafe {
            GdipCreateSolidFill(self.argb(color, alpha), &mut b);
        }
        b.cast()
    }
    fn pen(&self, color: Color, width: f32) -> *mut GpPen {
        self.pen_alpha(color, width, 255)
    }
    fn pen_alpha(&self, color: Color, width: f32, alpha: u8) -> *mut GpPen {
        let mut p = null_mut();
        unsafe {
            GdipCreatePen1(
                self.argb(color, alpha),
                width * self.scale,
                UnitPixel,
                &mut p,
            );
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
        }
        p
    }
    pub fn fill(&self, a: Rect, color: Color) {
        self.fill_alpha(a, color, 255);
    }
    pub fn fill_alpha(&self, a: Rect, color: Color, alpha: u8) {
        if a.w <= 0 || a.h <= 0 {
            return;
        }
        let s = self.scale;
        let b = self.brush_alpha(color, alpha);
        unsafe {
            GdipFillRectangle(
                self.g,
                b,
                a.x as f32 * s,
                a.y as f32 * s,
                a.w as f32 * s,
                a.h as f32 * s,
            );
            GdipDeleteBrush(b);
        }
    }
    pub fn panel(&self, a: Rect, rad: i32, color: Color, border: Option<Color>) {
        self.panel_alpha(a, rad, color, 255, border.map(|c| (c, 255)));
    }
    pub fn panel_alpha(
        &self,
        a: Rect,
        rad: i32,
        color: Color,
        fill_alpha: u8,
        border: Option<(Color, u8)>,
    ) {
        if a.w <= 0 || a.h <= 0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (
            a.x as f32 * s,
            a.y as f32 * s,
            a.w as f32 * s,
            a.h as f32 * s,
        );
        let d = (rad * 2).min(a.w).min(a.h) as f32 * s;
        if d < 1. {
            if fill_alpha > 0 {
                self.fill_alpha(a, color, fill_alpha);
            }
            return;
        }
        unsafe {
            let mut path = null_mut();
            if GdipCreatePath(FillModeWinding, &mut path) != 0 {
                return;
            }
            GdipAddPathArc(path, x, y, d, d, 180., 90.);
            GdipAddPathArc(path, x + w - d, y, d, d, 270., 90.);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0., 90.);
            GdipAddPathArc(path, x, y + h - d, d, d, 90., 90.);
            GdipClosePathFigure(path);
            if fill_alpha > 0 {
                let b = self.brush_alpha(color, fill_alpha);
                GdipFillPath(self.g, b, path);
                GdipDeleteBrush(b);
            }
            if let Some((c, alpha)) = border {
                let pen = self.pen_alpha(c, 1., alpha);
                GdipDrawPath(self.g, pen, path);
                GdipDeletePen(pen);
            }
            GdipDeletePath(path);
        }
    }
    pub fn card(&self, a: Rect) {
        if self.theme == Theme::Light {
            self.panel_alpha(a.at(0, 1, a.w, a.h), 12, INK, 10, None);
        }
        self.panel(a, 12, PAPER, Some(LINE));
    }
    pub fn parts(&self, a: Rect, parts: [u64; 3]) {
        let total = parts.iter().map(|&n| n as u128).sum::<u128>();
        if total == 0 {
            self.panel(a, 3, FAINT, None);
            return;
        }
        let mut prev = 0;
        let mut seen = 0u128;
        for (n, color) in parts.into_iter().zip([SEA, GOLD, FILL]) {
            if n == 0 {
                continue;
            }
            seen += n as u128;
            let end = ((seen * a.w.max(0) as u128 + total / 2) / total) as i32;
            if end > prev {
                let pad = if prev > 0 { (end - prev - 1).min(2) } else { 0 };
                self.panel(a.at(prev + pad, 0, end - prev - pad, a.h), 2, color, None);
                prev = end;
            }
        }
    }
    pub fn ellipse(&self, a: Rect, color: Color) {
        self.ellipse_alpha(a, color, 255);
    }
    pub fn ellipse_alpha(&self, a: Rect, color: Color, alpha: u8) {
        if a.w <= 0 || a.h <= 0 {
            return;
        }
        let s = self.scale;
        let b = self.brush_alpha(color, alpha);
        unsafe {
            GdipFillEllipse(
                self.g,
                b,
                a.x as f32 * s,
                a.y as f32 * s,
                a.w as f32 * s,
                a.h as f32 * s,
            );
            GdipDeleteBrush(b);
        }
    }
    pub fn arc(&self, a: Rect, start: f32, sweep: f32, width: f32, color: Color) {
        let s = self.scale;
        let p = self.pen(color, width);
        unsafe {
            GdipDrawArc(
                self.g,
                p,
                a.x as f32 * s,
                a.y as f32 * s,
                a.w as f32 * s,
                a.h as f32 * s,
                start,
                sweep,
            );
            GdipDeletePen(p);
        }
    }
    pub fn line(&self, x: i32, y: i32, xx: i32, yy: i32, color: Color) {
        self.stroke(&[(x, y), (xx, yy)], 1., color);
    }
    pub fn dashed_line(&self, x: i32, y: i32, xx: i32, yy: i32, color: Color, alpha: u8) {
        let pts = self.points(&[(x, y), (xx, yy)]);
        let p = self.pen_alpha(color, 1., alpha);
        unsafe {
            GdipSetPenDashStyle(p, DashStyleDash);
            GdipDrawLines(self.g, p, pts.as_ptr(), pts.len() as i32);
            GdipDeletePen(p);
        }
    }
    pub fn area_gradient(&self, coords: &[(i32, i32)], baseline: i32, bounds: Rect, color: Color) {
        if coords.len() < 2 || bounds.w <= 0 || bounds.h <= 0 {
            return;
        }
        let s = self.scale;
        let mut pts = Vec::with_capacity(coords.len() + 2);
        pts.push(PointF {
            X: coords[0].0 as f32 * s,
            Y: baseline as f32 * s,
        });
        for &(x, y) in coords {
            pts.push(PointF {
                X: x as f32 * s,
                Y: y as f32 * s,
            });
        }
        pts.push(PointF {
            X: coords.last().unwrap().0 as f32 * s,
            Y: baseline as f32 * s,
        });
        let rect = RectF {
            X: bounds.x as f32 * s,
            Y: bounds.y as f32 * s,
            Width: (bounds.w.max(1)) as f32 * s,
            Height: (bounds.h.max(1)) as f32 * s,
        };
        let top_alpha = if self.theme == Theme::Dark { 54 } else { 42 };
        let top = self.argb(color, top_alpha);
        let bottom = self.argb(color, 4);
        unsafe {
            let mut brush = null_mut();
            if GdipCreateLineBrushFromRect(
                &rect,
                top,
                bottom,
                LinearGradientModeVertical,
                WrapModeTileFlipXY,
                &mut brush,
            ) == 0
                && !brush.is_null()
            {
                GdipFillPolygon(
                    self.g,
                    brush.cast(),
                    pts.as_ptr(),
                    pts.len() as i32,
                    FillModeWinding,
                );
                GdipDeleteBrush(brush.cast());
            }
        }
    }
    fn points(&self, coords: &[(i32, i32)]) -> Vec<PointF> {
        coords
            .iter()
            .map(|(x, y)| PointF {
                X: *x as f32 * self.scale,
                Y: *y as f32 * self.scale,
            })
            .collect()
    }
    pub fn stroke(&self, coords: &[(i32, i32)], width: f32, color: Color) {
        self.stroke_alpha(coords, width, color, 255);
    }
    pub fn stroke_alpha(&self, coords: &[(i32, i32)], width: f32, color: Color, alpha: u8) {
        let pts = self.points(coords);
        let p = self.pen_alpha(color, width, alpha);
        unsafe {
            GdipDrawLines(self.g, p, pts.as_ptr(), pts.len() as i32);
            GdipDeletePen(p);
        }
    }
    pub fn poly(&self, coords: &[(i32, i32)], color: Color) {
        self.poly_alpha(coords, color, 255);
    }
    pub fn poly_alpha(&self, coords: &[(i32, i32)], color: Color, alpha: u8) {
        let pts = self.points(coords);
        let b = self.brush_alpha(color, alpha);
        unsafe {
            GdipFillPolygon(self.g, b, pts.as_ptr(), pts.len() as i32, FillModeWinding);
            GdipDeleteBrush(b);
        }
    }
}
