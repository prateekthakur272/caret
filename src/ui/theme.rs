//! Derived whole-app UI chrome palette from the active [`ThemeConfig`].
//!
//! Ensures switching presets (including light themes like Solarized Light) re-skins
//! the titlebar, sidebars, status bar, panels, and modals cohesively.

use gpui::{Hsla, rgb};

use crate::engine::{ThemeConfig, parse_hex_color};

/// Cohesive UI surface & accent colors derived from the active terminal theme.
#[derive(Debug, Clone, Copy)]
pub struct AppTheme {
    pub shell_bg: Hsla,
    pub chrome_bg: Hsla,
    pub canvas_bg: Hsla,
    pub surface_bg: Hsla,
    pub surface_hover: Hsla,
    pub surface_active: Hsla,
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_dim: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub git: Hsla,
    pub cyan: Hsla,
}

impl AppTheme {
    pub fn from_config(cfg: &ThemeConfig) -> Self {
        let bg = parse_hex_color(&cfg.background).unwrap_or(0x0d1117);
        let fg = parse_hex_color(&cfg.foreground).unwrap_or(0xe6edf3);
        let accent = parse_hex_color(&cfg.accent).unwrap_or(0x58a6ff);
        let red = parse_hex_color(&cfg.ansi[1]).unwrap_or(0xff7b72);
        let green = parse_hex_color(&cfg.ansi[2]).unwrap_or(0x3fb950);
        let yellow = parse_hex_color(&cfg.ansi[3]).unwrap_or(0xd29922);
        let magenta = parse_hex_color(&cfg.ansi[5]).unwrap_or(0xbc8cff);
        let cyan = parse_hex_color(&cfg.ansi[6]).unwrap_or(0x39c5cf);

        let r = ((bg >> 16) & 0xff) as f32;
        let g = ((bg >> 8) & 0xff) as f32;
        let b = (bg & 0xff) as f32;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let is_light = luma > 140.0;

        let mix = |a: u32, b: u32, t: f32| -> u32 {
            let ar = ((a >> 16) & 0xff) as f32;
            let ag = ((a >> 8) & 0xff) as f32;
            let ab = (a & 0xff) as f32;
            let br = ((b >> 16) & 0xff) as f32;
            let bg_c = ((b >> 8) & 0xff) as f32;
            let bb = (b & 0xff) as f32;
            let rr = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
            let rg = (ag + (bg_c - ag) * t).round().clamp(0.0, 255.0) as u32;
            let rb = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
            (rr << 16) | (rg << 8) | rb
        };

        let anchor_bg = if is_light { 0xffffff } else { 0x000000 };

        let shell_bg = mix(bg, anchor_bg, if is_light { 0.08 } else { 0.30 });
        let chrome_bg = mix(bg, 0x000000, if is_light { 0.05 } else { 0.18 });
        let surface_bg = mix(bg, fg, 0.05);
        let surface_hover = mix(bg, fg, 0.09);
        let surface_active = mix(bg, accent, 0.18);
        let border = mix(bg, fg, 0.17);
        let border_subtle = mix(bg, fg, 0.13);
        let text_muted = mix(fg, bg, 0.30);
        let text_dim = mix(fg, bg, 0.48);
        let accent_soft = mix(bg, accent, if is_light { 0.14 } else { 0.20 });

        Self {
            shell_bg: rgb(shell_bg).into(),
            chrome_bg: rgb(chrome_bg).into(),
            canvas_bg: rgb(bg).into(),
            surface_bg: rgb(surface_bg).into(),
            surface_hover: rgb(surface_hover).into(),
            surface_active: rgb(surface_active).into(),
            border: rgb(border).into(),
            border_subtle: rgb(border_subtle).into(),
            text: rgb(fg).into(),
            text_muted: rgb(text_muted).into(),
            text_dim: rgb(text_dim).into(),
            accent: rgb(accent).into(),
            accent_soft: rgb(accent_soft).into(),
            success: rgb(green).into(),
            warning: rgb(yellow).into(),
            danger: rgb(red).into(),
            git: rgb(magenta).into(),
            cyan: rgb(cyan).into(),
        }
    }
}
