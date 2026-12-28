//! Premultiplied BGRA for UpdateLayeredWindow. Text uses installed Windows
//! fonts so the label, ellipsis and icon follow the display's DPI.
use super::{Volume, apps::AppIcon, routes::Notice};
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::{RECT, SIZE},
        Graphics::Gdi::*,
    },
    core::{PCWSTR, w},
};

const WIDTH: f32 = 348.;
const HEIGHT: f32 = 92.;
const INK: u32 = 0xfff8f8f8;
const MINT: u32 = 0xff76e2bb;
const MUTE: u32 = 0xffff9292;

// Keep the window width and stack spacing fixed. Only the space to the
// left of the text and slider changes when a strip has multiple apps.
struct Badges {
    columns: usize,
    size: f32,
    left: f32,
    visible: usize,
    extra: usize,
}

impl Badges {
    fn new(count: usize) -> Self {
        let (columns, size, left) = match count {
            0 | 1 => (1, 32., 72.),
            2 => (2, 27., 94.),
            3 | 4 => (2, 23., 86.),
            _ => (3, 23., 112.),
        };
        let visible = if count > 6 { 5 } else { count };
        Self {
            columns,
            size,
            left,
            visible,
            extra: count - visible,
        }
    }

    fn position(&self, index: usize) -> (f32, f32) {
        let slots = self.visible + usize::from(self.extra > 0);
        let pitch = self.size + 3.;
        let row = index / self.columns;
        let items = (slots - row * self.columns).min(self.columns);
        let x = if slots == 1 { 28. } else { 26. };
        let offset = (self.columns - items) as f32 * 0.5;
        let y = if slots > self.columns {
            46. - pitch / 2.
        } else {
            46.
        };
        (
            x + (offset + (index % self.columns) as f32) * pitch,
            y + row as f32 * pitch - self.size / 2.,
        )
    }
}

fn title(label: &str, apps: &[AppIcon]) -> String {
    match apps {
        [] => label.to_owned(),
        [one] => format!("{label}  ·  {}", one.name),
        [a, b] => format!("{label}  ·  {}, {}", a.name, b.name),
        _ => format!("{label}  ·  {} applis", apps.len()),
    }
}

pub(super) struct Frame {
    pub dc: HDC,
    pub size: SIZE,
    old: HGDIOBJ,
    bitmap: HBITMAP,
    pixels: *mut u32,
    scale: f32,
}

impl Frame {
    pub fn new(scale: f32) -> Option<Self> {
        let size = SIZE {
            cx: (WIDTH * scale).round() as i32,
            cy: (HEIGHT * scale).round() as i32,
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            SetBkMode(dc, TRANSPARENT as i32);
            Some(Self {
                dc,
                size,
                old,
                bitmap,
                pixels: bits.cast(),
                scale,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // The selected top-down DIB contains exactly cx * cy 32-bit pixels.
        // Flush batched GDI text operations before accessing that memory.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, (self.size.cx * self.size.cy) as usize)
        }
    }

    fn text(
        &self,
        value: &str,
        bounds: [f32; 4],
        height: f32,
        font: PCWSTR,
        color: u32,
        align: u32,
    ) {
        let [left, top, right, bottom] = bounds.map(|x| (x * self.scale).round() as i32);
        let mut rect = RECT {
            left,
            top,
            right,
            bottom,
        };
        let text = value.encode_utf16().collect::<Vec<_>>();
        unsafe {
            let face = CreateFontW(
                -(height * self.scale).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                0,
                font,
            );
            if face.is_null() {
                return;
            }
            let old = SelectObject(self.dc, face);
            SetTextColor(self.dc, color.swap_bytes() >> 8);
            DrawTextW(
                self.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            DeleteObject(face);
        }
    }

    pub fn draw(&mut self, volume: &Volume, apps: &[AppIcon]) {
        if let Some(state) = volume.voice_status {
            self.panel(None);
            self.text(
                volume.glyph,
                [22., 24., 66., 68.],
                26.,
                w!("Segoe MDL2 Assets"),
                INK,
                DT_CENTER,
            );
            self.text(
                &volume.label,
                [72., 24., 254., 68.],
                16.,
                w!("Segoe UI Semibold"),
                INK,
                DT_LEFT,
            );
            self.text(
                state,
                [256., 24., 317., 68.],
                15.,
                w!("Segoe UI Semibold"),
                MINT,
                DT_RIGHT,
            );
            self.restore_alpha();
            return;
        }
        let muted = volume.muted;
        let accent = if muted { 0xff929292 } else { MINT };
        let badges = Badges::new(apps.len());
        let start = badges.left + 2.;
        let knob = start + (314. - start) * f32::from(volume.percent) / 100.;
        self.panel(Some((start, knob, accent)));
        self.draw_apps(&badges, apps);
        self.volume_text(volume, apps, badges.left);
        self.restore_alpha();
    }

    fn panel(&mut self, slider: Option<(f32, f32, u32)>) {
        let scale = self.scale;
        let width = self.size.cx as usize;
        let radius = 14.;
        let aa = |distance: f32| (0.5 - distance * scale).clamp(0., 1.);
        for (i, pixel) in self.pixels().iter_mut().enumerate() {
            let x = (i % width) as f32 / scale + 0.5 / scale;
            let y = (i / width) as f32 / scale + 0.5 / scale;
            let dx = (x - x.clamp(26., WIDTH - 26.)).abs();
            let dy = (y - y.clamp(26., HEIGHT - 26.)).abs();
            let edge = (dx * dx + dy * dy).sqrt() - radius;
            let shadow = (50. * (1. - edge.max(0.) / 12.).max(0.).powi(2)) as u32;
            let surface = blend(0xff515151, 0xff252525, aa(edge + 1.));
            *pixel = blend(shadow << 24, surface, aa(edge));
            if let Some((start, knob, accent)) = slider
                && (49.0..70.).contains(&y)
                && (63.0..325.).contains(&x)
            {
                let distance = |cx: f32| ((x - cx).powi(2) + (y - 59.).powi(2)).sqrt();
                let track = if x < knob { accent } else { 0xff767676 };
                *pixel = blend(*pixel, track, aa(distance(x.clamp(start, 314.)) - 2.));
                *pixel = blend(*pixel, 0xff171717, aa(distance(knob) - 9.));
                *pixel = blend(*pixel, 0xff474747, aa(distance(knob) - 8.));
                *pixel = blend(*pixel, accent, aa(distance(knob) - 5.));
            }
        }
    }

    fn draw_apps(&mut self, layout: &Badges, apps: &[AppIcon]) {
        let scale = self.scale;
        let width = self.size.cx as usize;
        let side = (layout.size * scale).round() as usize;
        for (index, app) in apps.iter().take(layout.visible).enumerate() {
            let (x, y) = layout.position(index);
            if app.rgba.len() != 32 * 32 * 4 {
                let initial = app.name.chars().take(1).collect::<String>().to_uppercase();
                self.text(
                    &initial,
                    [x, y, x + layout.size, y + layout.size],
                    layout.size * 0.65,
                    w!("Segoe UI Semibold"),
                    MINT,
                    DT_CENTER,
                );
                continue;
            }
            let x0 = (x * scale).round() as usize;
            let y0 = (y * scale).round() as usize;
            let pixels = self.pixels();
            // Interpolate on the opaque panel so transparent edges stay
            // clean at fractional Windows scaling (125%, 150%, etc.).
            let sample = |d: usize| {
                let p = ((d as f32 + 0.5) * 32. / side as f32 - 0.5).clamp(0., 31.);
                (p as usize, (p as usize + 1).min(31), p.fract())
            };
            for dy in 0..side {
                let (top, bottom, fy) = sample(dy);
                let row = (y0 + dy) * width + x0;
                for (dx, pixel) in pixels[row..row + side].iter_mut().enumerate() {
                    let (left, right, fx) = sample(dx);
                    let color = |x, y| {
                        let i: usize = (y * 32 + x) * 4;
                        let rgba = &app.rgba[i..i + 4];
                        blend(
                            *pixel,
                            u32::from_be_bytes([255, rgba[0], rgba[1], rgba[2]]),
                            f32::from(rgba[3]) / 255.,
                        )
                    };
                    let line = |y| blend(color(left, y), color(right, y), fx);
                    *pixel = blend(line(top), line(bottom), fy);
                }
            }
        }
        if layout.extra > 0 {
            let (x, y) = layout.position(layout.visible);
            self.text(
                &format!("+{}", layout.extra),
                [x - 1., y, x + layout.size + 3., y + layout.size],
                if layout.extra < 100 { 13. } else { 11. },
                w!("Segoe UI Semibold"),
                INK,
                DT_CENTER,
            );
        }
    }

    fn volume_text(&self, volume: &Volume, apps: &[AppIcon], left: f32) {
        let muted = volume.muted;
        let value = if muted {
            "Muet".into()
        } else {
            format!("{} %", volume.percent)
        };
        let face = w!("Segoe UI Semibold");
        self.text(
            &title(&volume.label, apps),
            [left, 20., 254., 46.],
            15.,
            face,
            INK,
            DT_LEFT,
        );
        self.text(
            &value,
            [256., 20., 317., 46.],
            15.,
            face,
            if muted { MUTE } else { INK },
            DT_RIGHT,
        );
        if apps.is_empty() {
            self.text(
                volume.glyph,
                [22., 24., 66., 68.],
                26.,
                w!("Segoe MDL2 Assets"),
                if muted { MUTE } else { INK },
                DT_CENTER,
            );
        }
    }

    pub fn draw_route(&mut self, notice: &Notice, apps: &[AppIcon]) {
        self.panel(None);
        let badges = Badges::new(apps.len());
        self.draw_apps(&badges, apps);
        let (status, color) = if notice.enabled {
            ("Activé", MINT)
        } else {
            ("Désactivé", MUTE)
        };
        let face = w!("Segoe UI Semibold");
        let left = badges.left;
        let (glyph, size, title_end, output_left, status_top) = if apps.is_empty() {
            ([22., 24., 66., 68.], 26., 230., left, 24.)
        } else {
            ([left, 46., left + 18., 68.], 15., 317., left + 23., 46.)
        };
        self.text(
            notice.glyph,
            glyph,
            size,
            w!("Segoe MDL2 Assets"),
            INK,
            DT_CENTER,
        );
        self.text(
            &title(&notice.label, apps),
            [left, 21., title_end, 46.],
            15.,
            face,
            INK,
            DT_LEFT,
        );
        let output_end = if notice.enabled { 264. } else { 242. };
        self.text(
            &notice.destination,
            [output_left, 46., output_end, 68.],
            if apps.len() > 4 { 13. } else { 14. },
            w!("Segoe UI"),
            0xffc7c7c7,
            DT_LEFT,
        );
        self.text(
            status,
            [output_end + 2., status_top, 317., 68.],
            15.,
            face,
            color,
            DT_RIGHT,
        );
        self.restore_alpha();
    }

    fn restore_alpha(&mut self) {
        let scale = self.scale;
        let width = self.size.cx as usize;
        // DrawTextW clears alpha. All text rectangles are inside the flat,
        // opaque portion of the panel, away from its rounded corners.
        for row in self
            .pixels()
            .chunks_exact_mut(width)
            .take((68. * scale).round() as usize)
            .skip((20. * scale).round() as usize)
        {
            for pixel in &mut row[(22. * scale).round() as usize..(317. * scale).round() as usize] {
                *pixel |= 0xff000000;
            }
        }
    }
}

fn blend(a: u32, b: u32, fraction: f32) -> u32 {
    if fraction <= 0. {
        return a;
    }
    if fraction >= 1. {
        return b;
    }
    let mut px = a.to_le_bytes();
    for (x, y) in px.iter_mut().zip(b.to_le_bytes()) {
        *x = (f32::from(*x) * (1. - fraction) + f32::from(y) * fraction).round() as u8;
    }
    u32::from_le_bytes(px)
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_rows_fit_inside_the_panel_and_leave_the_volume_track_clear() {
        for count in 0..=100 {
            let layout = Badges::new(count);
            assert_eq!(layout.visible + layout.extra, count);
            let slots = layout.visible + usize::from(layout.extra > 0);
            assert_eq!(slots, count.min(6));
            for i in 0..slots {
                let (x, y) = layout.position(i);
                assert!(x >= 22. && x + layout.size <= layout.left - 8.);
                assert!(y >= 20. && y + layout.size <= 72.);
                for j in 0..i {
                    let (u, v) = layout.position(j);
                    assert!((x - u).abs().max((y - v).abs()) >= layout.size + 2.);
                }
            }
        }
    }
}
