//! Unified brand constants and procedural logo rasterizer for **System Budgeter**.
//!
//! Renders the exact minimalist System Budgeter icon (rounded dark obsidian tile with slate
//! border and three colored horizontal resource budget bars plus cyan indicator dot) at any
//! square pixel size with 4x4 supersampled anti-aliasing and zero external image dependencies.

pub const APP_NAME: &str = "System Budgeter";
pub const APP_UPPER: &str = "SYSTEM BUDGETER";
pub const APP_SLUG: &str = "system-budgeter";
pub const APP_REGISTRY_VALUE: &str = "SystemBudgeter";
pub const LEGACY_REGISTRY_VALUE: &str = "CoreAlloc";

/// Brand palette RGB triplets matching `assets/logo.svg` and the desktop UI theme.
pub const COLOR_TILE_BG: [u8; 3] = [0x11, 0x16, 0x22]; // #111622 dark obsidian
pub const COLOR_TILE_BORDER: [u8; 3] = [0x2D, 0x37, 0x48]; // #2D3748 crisp slate
pub const COLOR_TRACK: [u8; 3] = [0x1C, 0x25, 0x38]; // #1C2538 recessed bar track
pub const COLOR_BAR_GAME: [u8; 3] = [0xFF, 0x46, 0x55]; // #FF4655 Valorant crimson
pub const COLOR_BAR_MEDIA: [u8; 3] = [0x1D, 0xB9, 0x54]; // #1DB954 Spotify emerald
pub const COLOR_BAR_COMMS: [u8; 3] = [0x58, 0x65, 0xF2]; // #5865F2 Discord blurple
pub const COLOR_ACCENT_DOT: [u8; 3] = [0x38, 0xBD, 0xF8]; // #38BDF8 tactical cyan

/// Signed distance to an axis-aligned rounded rectangle defined by `[x0, x1] x [y0, y1]`
/// and corner radius `r`. Negative values are inside the shape.
#[inline]
fn sdf_rounded_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5 - r).max(0.0);
    let hy = ((y1 - y0) * 0.5 - r).max(0.0);
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - r
}

/// Evaluates the logo color in premultiplied RGBA `[r, g, b, a]` (0..=255) at a single sample
/// point `(u, v)` in the canonical `256 x 256` SVG design coordinate space.
#[inline]
fn sample_logo(u: f32, v: f32) -> [f32; 4] {
    // Outer rounded tile (10..246, radius 52).
    if sdf_rounded_rect(u, v, 10.0, 10.0, 246.0, 246.0, 52.0) > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Crisp slate border vs dark obsidian interior (18..238, radius 44).
    let mut rgb = if sdf_rounded_rect(u, v, 18.0, 18.0, 238.0, 238.0, 44.0) <= 0.0 {
        COLOR_TILE_BG
    } else {
        COLOR_TILE_BORDER
    };

    // Recessed horizontal meter tracks (rows at y=50..86, 110..146, 170..206).
    let in_track = sdf_rounded_rect(u, v, 38.0, 50.0, 218.0, 86.0, 18.0) <= 0.0
        || sdf_rounded_rect(u, v, 38.0, 110.0, 218.0, 146.0, 18.0) <= 0.0
        || sdf_rounded_rect(u, v, 38.0, 170.0, 218.0, 206.0, 18.0) <= 0.0;
    if in_track {
        rgb = COLOR_TRACK;
    }

    // Top bar (~72%): Valorant crimson + tactical cyan dot on the right.
    if sdf_rounded_rect(u, v, 38.0, 50.0, 168.0, 86.0, 18.0) <= 0.0 {
        rgb = COLOR_BAR_GAME;
    } else {
        let dx = u - 200.0;
        let dy = v - 68.0;
        if dx * dx + dy * dy <= 16.0 * 16.0 {
            rgb = COLOR_ACCENT_DOT;
        } else if sdf_rounded_rect(u, v, 38.0, 110.0, 126.0, 146.0, 18.0) <= 0.0 {
            // Middle bar (~49%): Emerald.
            rgb = COLOR_BAR_MEDIA;
        } else if sdf_rounded_rect(u, v, 38.0, 170.0, 110.0, 206.0, 18.0) <= 0.0 {
            // Bottom bar (40%): Blurple.
            rgb = COLOR_BAR_COMMS;
        }
    }

    [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 255.0]
}

/// Renders the unified System Budgeter logo as an `RGBA8888` pixel buffer of dimensions
/// `size x size` (`size * size * 4` bytes) using 4x4 supersampled anti-aliasing.
///
/// Suitable for `egui::IconData` window/taskbar icons and cross-platform rendering.
pub fn logo_rgba(size: u32) -> Vec<u8> {
    if size == 0 {
        return Vec::new();
    }

    let side = size as usize;
    let mut out = vec![0u8; side * side * 4];
    let scale = 256.0 / size as f32;
    const SUB: usize = 4;
    const INV_SAMPLES: f32 = 1.0 / (SUB * SUB) as f32;
    const SUB_STEP: f32 = 1.0 / SUB as f32;

    for y in 0..side {
        for x in 0..side {
            let mut sum_r = 0.0f32;
            let mut sum_g = 0.0f32;
            let mut sum_b = 0.0f32;
            let mut sum_a = 0.0f32;

            for sy in 0..SUB {
                let v = (y as f32 + (sy as f32 + 0.5) * SUB_STEP) * scale;
                for sx in 0..SUB {
                    let u = (x as f32 + (sx as f32 + 0.5) * SUB_STEP) * scale;
                    let s = sample_logo(u, v);
                    // Premultiply RGB by sample alpha for clean edge anti-aliasing.
                    let alpha_norm = s[3] / 255.0;
                    sum_r += s[0] * alpha_norm;
                    sum_g += s[1] * alpha_norm;
                    sum_b += s[2] * alpha_norm;
                    sum_a += s[3];
                }
            }

            let avg_a = sum_a * INV_SAMPLES;
            let idx = (y * side + x) * 4;
            if avg_a > 0.5 {
                let avg_alpha_norm = avg_a / 255.0;
                let r = (sum_r * INV_SAMPLES / avg_alpha_norm).clamp(0.0, 255.0);
                let g = (sum_g * INV_SAMPLES / avg_alpha_norm).clamp(0.0, 255.0);
                let b = (sum_b * INV_SAMPLES / avg_alpha_norm).clamp(0.0, 255.0);
                out[idx] = r.round() as u8;
                out[idx + 1] = g.round() as u8;
                out[idx + 2] = b.round() as u8;
                out[idx + 3] = avg_a.round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    out
}

/// Renders the unified System Budgeter logo as a `BGRA8888` pixel buffer of dimensions
/// `size x size` (`size * size * 4` bytes), ready for Win32 `CreateDIBSection` tray icons.
pub fn logo_bgra(size: u32) -> Vec<u8> {
    let mut buf = logo_rgba(size);
    for i in (0..buf.len()).step_by(4) {
        buf.swap(i, i + 2);
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_color_near(rgba: &[u8], target: [u8; 3], tolerance: i32) -> bool {
        (0..rgba.len()).step_by(4).any(|i| {
            rgba[i + 3] >= 240
                && (rgba[i] as i32 - target[0] as i32).abs() <= tolerance
                && (rgba[i + 1] as i32 - target[1] as i32).abs() <= tolerance
                && (rgba[i + 2] as i32 - target[2] as i32).abs() <= tolerance
        })
    }

    #[test]
    fn logo_rgba_dimensions_and_opacity() {
        let rgba = logo_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);

        let opaque_pixels = (0..rgba.len())
            .step_by(4)
            .filter(|&i| rgba[i + 3] > 200)
            .count();
        let transparent_pixels = (0..rgba.len())
            .step_by(4)
            .filter(|&i| rgba[i + 3] == 0)
            .count();

        assert!(
            opaque_pixels > 600,
            "expected rounded tile to cover majority of 32x32 icon, got {} opaque pixels",
            opaque_pixels
        );
        assert!(
            transparent_pixels > 20,
            "expected transparent rounded corners outside tile, got {} transparent pixels",
            transparent_pixels
        );
    }

    #[test]
    fn logo_rgba_contains_all_brand_accents() {
        let rgba = logo_rgba(64);
        assert_eq!(rgba.len(), 64 * 64 * 4);

        assert!(
            has_color_near(&rgba, COLOR_TILE_BG, 4),
            "missing dark obsidian tile background"
        );
        assert!(
            has_color_near(&rgba, COLOR_BAR_GAME, 6),
            "missing crimson game budget bar"
        );
        assert!(
            has_color_near(&rgba, COLOR_BAR_MEDIA, 6),
            "missing emerald media budget bar"
        );
        assert!(
            has_color_near(&rgba, COLOR_BAR_COMMS, 6),
            "missing blurple comms budget bar"
        );
        assert!(
            has_color_near(&rgba, COLOR_ACCENT_DOT, 8),
            "missing cyan tactical indicator dot"
        );
    }

    #[test]
    fn logo_bgra_swaps_red_and_blue_channels() {
        let rgba = logo_rgba(32);
        let bgra = logo_bgra(32);
        assert_eq!(rgba.len(), bgra.len());
        for i in (0..rgba.len()).step_by(4) {
            assert_eq!(rgba[i], bgra[i + 2]);
            assert_eq!(rgba[i + 1], bgra[i + 1]);
            assert_eq!(rgba[i + 2], bgra[i]);
            assert_eq!(rgba[i + 3], bgra[i + 3]);
        }
    }
}
