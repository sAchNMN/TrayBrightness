use super::*;
use windows_sys::Win32::{System::Registry::*, UI::Input::KeyboardAndMouse::IsWindowEnabled};

thread_local! {
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn theme() -> bool {
    let mut light = 0u32;
    let mut bytes = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut light as *mut u32).cast(),
            &mut bytes,
        );
    }
    LIGHT.replace(light != 0) != (light != 0)
}

#[derive(Clone, Copy)]
enum Thumb {
    Normal,
    Hovered,
    Pressed,
}

pub(super) fn shape(window: HWND, w: i32, h: i32, diameter: i32) {
    unsafe {
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, diameter, diameter);
        // Windows owns a successfully assigned region.
        if !region.is_null() && SetWindowRgn(window, region, 0) == 0 {
            DeleteObject(region);
        }
    }
}

pub(super) struct Painter {
    dpi: u32,
    number: HFONT,
    title: HFONT,
    small: HFONT,
    pixels: Vec<u32>,
    width: i32,
}

impl Drop for Painter {
    fn drop(&mut self) {
        for font in [self.number, self.title, self.small] {
            if !font.is_null() {
                unsafe { DeleteObject(font) };
            }
        }
    }
}

impl Painter {
    fn new(dpi: u32) -> Self {
        let font = |name, size, weight| unsafe {
            CreateFontW(
                -scale(size, dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                0,
                0,
                u32::from(ANTIALIASED_QUALITY),
                0,
                wide(name).as_ptr(),
            )
        };
        Self {
            dpi,
            number: font("Segoe UI Variable Display", 16, 600),
            title: font("Microsoft YaHei UI", 15, 600),
            small: font("Microsoft YaHei UI", 13, 400),
            pixels: Vec::new(),
            width: 0,
        }
    }

    // Coverage of a rounded rectangle at each pixel centre. The same primitive
    // draws the border, circular thumb, progress and rounded ends at any DPI.
    fn rounded(&mut self, rect: [f32; 4], radius: f32, rgb: u32) {
        let [left, top, right, bottom] = rect;
        let height = self.pixels.len() as i32 / self.width;
        for y in (top as i32).max(0)..(bottom.ceil() as i32).min(height) {
            let py = y as f32 + 0.5;
            let dy = (top + radius - py).max(py - bottom + radius).max(0.0);
            let row = &mut self.pixels[(y * self.width) as usize..];
            for x in (left as i32).max(0)..(right.ceil() as i32).min(self.width) {
                let px = x as f32 + 0.5;
                let dx = (left + radius - px).max(px - right + radius).max(0.0);
                let coverage = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                let pixel = &mut row[x as usize];
                if coverage >= 1.0 {
                    *pixel = rgb;
                } else if coverage > 0.0 {
                    *pixel = blend(*pixel, rgb, coverage);
                }
            }
        }
    }

    fn circle(&mut self, x: f32, y: f32, r: f32, rgb: u32) {
        self.rounded([x - r, y - r, x + r, y + r], r, rgb);
    }

    fn sun(&mut self, x: f32, y: f32, ink: u32) {
        let d = self.dpi as f32 / 96.;
        self.circle(x, y, 4.5 * d, ink);
        for i in 0..8 {
            let (sy, sx) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            for r in [7., 8., 9.] {
                self.circle(x + sx * r * d, y + sy * r * d, 0.96 * d, ink);
            }
        }
    }

    fn bar(
        &mut self,
        edges: (f32, f32),
        y: f32,
        value: u8,
        osd: bool,
        enabled: bool,
        thumb: Thumb,
    ) {
        let (left, right) = edges;
        let d = self.dpi as f32 / 96.;
        let light = LIGHT.get();
        let track = if light { 0xd6d7dc } else { 0x53545a };
        let x = left + (right - left) * f32::from(value) / 100.;
        let r = if osd { 4.0 * d } else { 5.0 * d };
        self.rounded([left - r, y - r, right + r, y + r], r, track);
        if !enabled {
            return;
        }
        let fill = match (osd, light) {
            (true, false) => 0xf8f8fc,
            (true, true) => 0x303136,
            (false, false) => 0x409cff,
            (false, true) => 0x087aff,
        };
        if value > 0 {
            self.rounded([left - r, y - r, x + r, y + r], r, fill);
        }
        let size = if osd { 7. } else { 10. };
        let (knob, shadow, color) = match thumb {
            Thumb::Normal => (size, 1.1, 0xffffff),
            Thumb::Hovered => (size + 1.5, 1.2, 0xffffff),
            Thumb::Pressed => (size + 0.5, 0.6, 0xdce9fc),
        };
        let knob = knob * d;
        self.circle(
            x,
            y + shadow * d,
            knob + shadow * d,
            if light { 0xc8c9ce } else { 0x202126 },
        );
        self.circle(
            x,
            y,
            knob + 0.65 * d,
            if light { 0xbfc0c4 } else { 0x787980 },
        );
        self.circle(x, y, knob, color);
    }

    fn surface(
        &mut self,
        dc: HDC,
        (width, height): (i32, i32),
        view: View,
        osd: bool,
        slider: Option<(u8, bool)>,
        thumb: Thumb,
    ) {
        let dpi = self.dpi;
        let s = |v| scale(v, dpi);
        let w = width as f32;
        let h = height as f32;
        let light = LIGHT.get();
        let (bg, rim, ink) = if light {
            (0xf6f6f8, 0xc7c8cd, 0x1c1c1e)
        } else {
            (0x292a2e, 0x525358, 0xf5f5f7)
        };
        self.width = width;
        self.pixels.resize((width * height) as usize, bg);
        if let Some((value, enabled)) = slider {
            self.pixels.fill(bg);
            self.bar(
                (s(12) as f32, w - s(12) as f32),
                h / 2.,
                value,
                false,
                enabled,
                thumb,
            );
        } else {
            self.pixels.fill(rim);
            let radius = if osd { h / 2. } else { s(18) as f32 };
            self.rounded([1., 1., w - 1., h - 1.], radius - 1., bg);
            let cy = if osd { h / 2. } else { s(25) as f32 };
            self.sun(s(if osd { 26 } else { 25 }) as f32, cy, ink);
            if view.detail.is_empty() {
                if osd {
                    self.bar(
                        (s(48) as f32, w - s(68) as f32),
                        cy,
                        view.value.unwrap_or(0),
                        true,
                        true,
                        thumb,
                    );
                }
                if view.status == Status::Pending {
                    self.circle(
                        w - s(if osd { 33 } else { 69 }) as f32,
                        if osd { cy + s(15) as f32 } else { cy },
                        2. * dpi as f32 / 96.,
                        if light { 0x65656b } else { 0xb8b9bf },
                    );
                }
            }
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        unsafe {
            SetDIBitsToDevice(
                dc,
                0,
                0,
                width as u32,
                height as u32,
                0,
                0,
                0,
                height as u32,
                self.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
        if slider.is_some() {
            return;
        }
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        let color = ink.swap_bytes() >> 8;
        let row = RECT {
            left: s(43),
            top: 0,
            right: width - s(16),
            bottom: if osd { height } else { s(50) },
        };
        if !view.detail.is_empty() {
            draw(dc, self.small, color, view.detail, row, DT_LEFT);
            return;
        }
        if !osd {
            draw(dc, self.title, color, "亮度", row, DT_LEFT);
        }
        if let Some(value) = view.value {
            let (rect, alignment) = if osd {
                (
                    RECT {
                        left: width - s(58),
                        right: width - s(8),
                        ..row
                    },
                    DT_CENTER,
                )
            } else {
                (row, DT_RIGHT)
            };
            draw(
                dc,
                self.number,
                color,
                &format!("{value}%"),
                rect,
                alignment,
            );
        }
    }
}

fn blend(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * amount + 0.5) as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

pub(super) fn paint_slider(window: HWND) -> LRESULT {
    // Native invalidation only covers the system thumb bounds, which differ from ours.
    unsafe { InvalidateRect(window, null_mut(), 0) };
    let pos = unsafe { SendMessageW(window, TBM_GETPOS, 0, 0) }.clamp(0, 100);
    render(
        window,
        false,
        Some((pos as u8, unsafe { IsWindowEnabled(window) } != 0)),
    )
}

pub(super) fn paint(window: HWND, osd: bool) -> LRESULT {
    render(window, osd, None)
}

fn render(window: HWND, osd: bool, slider: Option<(u8, bool)>) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(window, &mut ps) };
    let mut bounds = RECT::default();
    unsafe { GetClientRect(window, &mut bounds) };
    let dpi = unsafe { GetDpiForWindow(window).max(96) };
    let view = VIEW.get();
    let owns_track = |track: HWND| {
        track == window
            || (osd && !track.is_null() && unsafe { GetWindow(track, GW_OWNER) } == window)
    };
    let thumb = if owns_track(DRAG.get()) {
        Thumb::Pressed
    } else if owns_track(HOT.get()) {
        Thumb::Hovered
    } else {
        Thumb::Normal
    };
    if bounds.right > 0 && bounds.bottom > 0 {
        PAINTER.with_borrow_mut(|cache| {
            if cache.as_ref().is_none_or(|p| p.dpi != dpi) {
                *cache = Some(Painter::new(dpi));
            }
            cache.as_mut().unwrap().surface(
                dc,
                (bounds.right, bounds.bottom),
                view,
                osd,
                slider,
                thumb,
            );
        });
    }
    unsafe { EndPaint(window, &ps) };
    #[cfg(feature = "desktop-test")]
    if slider.is_none() {
        crate::diagnostics::painted(osd, view);
    }
    0
}
