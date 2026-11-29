//! Ícones em duas tintas, preservando a transparência e os detalhes dos bitmaps.

use std::sync::{Arc, OnceLock};

use tiny_skia::Pixmap;

/// Guarda as versões do ícone sem converter pixels a cada quadro do Dock.
#[derive(Clone)]
pub struct Icon(Arc<Images>);

struct Images {
    original: Pixmap,
    black: OnceLock<Pixmap>,
    white: OnceLock<Pixmap>,
    gray: OnceLock<Pixmap>,
}

impl Icon {
    pub fn new(original: Pixmap) -> Self {
        Self(Arc::new(Images { original, black: OnceLock::new(), white: OnceLock::new(), gray: OnceLock::new() }))
    }

    pub fn original(&self) -> &Pixmap {
        &self.0.original
    }

    pub fn grayscale(&self) -> &Pixmap {
        self.0.gray.get_or_init(|| {
            let mut p = self.original().clone();
            for c in p.data_mut().chunks_exact_mut(4) {
                let y = (77 * u32::from(c[0]) + 150 * u32::from(c[1]) + 29 * u32::from(c[2]) + 128) / 256;
                c[..3].fill(y as u8);
            }
            p
        })
    }

    pub fn variant(&self, themed: bool, light: bool) -> &Pixmap {
        if !themed {
            return self.original();
        }
        let pair = if light { &self.0.black } else { &self.0.white };
        pair.get_or_init(|| monochrome(self.original(), light))
    }
}

pub fn monochrome(icon: &Pixmap, light: bool) -> Pixmap {
    let mut result = icon.clone();
    tint_rgba(result.data_mut(), light);
    result
}

/// Os pixels de tiny-skia estão em RGBA pré-multiplicado. O relevo é codificado em alfa:
/// a imagem só tem tinta preta ou branca, mas as áreas de um ícone colorido ainda se distinguem.
fn tint_rgba(bytes: &mut [u8], light: bool) {
    fn luminance(p: &[u8]) -> u32 {
        let (r, g, b, a) = (u32::from(p[0]), u32::from(p[1]), u32::from(p[2]), u32::from(p[3]));
        ((54 * r + 183 * g + 19 * b) * 255 / (256 * a.max(1))).min(255)
    }

    let (lo, hi) = bytes.chunks_exact(4).filter(|p| p[3] >= 32)
        .map(luminance)
        .fold((255, 0), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let range = hi.saturating_sub(lo);
    for pixel in bytes.chunks_exact_mut(4) {
        let a = u32::from(pixel[3]);
        let ink = if range >= 24 {
            let shade = luminance(pixel).saturating_sub(lo).min(range);
            let relief = if light { range - shade } else { shade };
            // Garante que o contorno da silhueta continue visível nas áreas menos contrastadas.
            100 + 155 * relief / range
        } else {
            255
        };
        let alpha = ((a * ink + 127) / 255) as u8;
        pixel[..3].fill(if light { 0 } else { alpha });
        pixel[3] = alpha;
    }
}

/// A cor do app continua servindo de base à barra sobre janelas maximizadas. Aproxima
/// cores conflitantes do fundo claro/escuro para que a tinta do ícone tenha contraste.
pub fn contrasting_background(rgb: [u8; 3], light: bool) -> [u8; 3] {
    let [r, g, b] = rgb.map(u32::from);
    let luma = (54 * r + 183 * g + 19 * b) / 256;
    let target: u32 = if light { 168 } else { 84 };
    let amount = if light {
        target.saturating_sub(luma) * 255 / (255 - luma).max(1)
    } else {
        luma.saturating_sub(target) * 255 / luma.max(1)
    };
    let paper = if light { 255 } else { 0 };
    rgb.map(|v| ((u32::from(v) * (255 - amount) + paper * amount) / 255) as u8)
}

/// Ícone da janela de configurações, selecionado em tempo de execução. O recurso
/// original do executável continua disponível para o Explorer e para a janela sem tema.
pub struct WindowIcon(windows::Win32::UI::WindowsAndMessaging::HICON);

impl WindowIcon {
    pub fn from_asset(asset: windows::Win32::UI::WindowsAndMessaging::HICON, size: u32, light: bool) -> Option<Self> {
        use windows::Win32::Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
        };
        use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
        if asset.is_invalid() || size == 0 {
            return None;
        }
        let original = crate::tray::render_icon(asset, size)?;
        let image = monochrome(&original, light);
        let px = size as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let stride = (size as usize).div_ceil(16) * 2;
        let mut mask = vec![0u8; stride * size as usize];
        for (i, rgba) in image.data().chunks_exact(4).enumerate() {
            if rgba[3] == 0 {
                let (x, y) = (i % size as usize, i / size as usize);
                mask[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }

        unsafe {
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let and = CreateBitmap(px, px, 1, 1, Some(mask.as_ptr().cast()));
            let result = if and.is_invalid() {
                None
            } else {
                let dest = std::slice::from_raw_parts_mut(bits.cast::<u8>(), image.data().len());
                // No modo monocromático os três canais são iguais (RGBA == BGRA).
                dest.copy_from_slice(image.data());
                CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: and, hbmColor: dib, ..Default::default() }).ok()
            };
            let _ = DeleteObject(dib.into());
            if !and.is_invalid() {
                let _ = DeleteObject(and.into());
            }
            result.map(Self)
        }
    }

    pub fn handle(&self) -> windows::Win32::UI::WindowsAndMessaging::HICON {
        self.0
    }
}

impl Drop for WindowIcon {
    fn drop(&mut self) {
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(self.0); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glifo_preserva_o_alfa_pre_multiplicado() {
        let mut p = [0, 0, 0, 0, 50, 50, 50, 100, 125, 125, 125, 250];
        tint_rgba(&mut p, false);
        assert_eq!(p, [0, 0, 0, 0, 100, 100, 100, 100, 250, 250, 250, 250]);
        tint_rgba(&mut p, true);
        assert_eq!(p, [0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 250]);
    }

    #[test]
    fn icone_colorido_conserva_separacao_entre_as_areas() {
        let original = [18, 30, 60, 255, 242, 228, 184, 255, 0, 0, 0, 0];
        let mut black = original;
        let mut white = original;
        tint_rgba(&mut black, true);
        tint_rgba(&mut white, false);
        assert!(black[3] > black[7] && white[3] < white[7]);
        assert_eq!(&black[8..], &[0; 4]);
        assert_eq!(&white[8..], &[0; 4]);
    }
}
