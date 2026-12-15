//! Kite 示例扩展：色彩编码转换与查看器（模板仓库）。
//!
//! 功能：
//! * 实时预览当前颜色，并给出与黑/白文字的对比度；
//! * HEX / RGB / HSL / HSV / CMYK 五种编码同步换算，点击任意格式复制；
//! * R/G/B 通道微调、随机配色、16 色预设色板。
//!
//! 这个仓库同时是“新扩展模板”：从 kite-ext-color 生成新仓库后，改写
//! `Cargo.toml` 的包名、`src/lib.rs` 的界面与 `export_extension!` 元数据即可，
//! GitHub Actions 会自动把它放进 Kite 工作区编译并发布 DLL。

use kite_sdk::gpui::{ClickEvent, FontWeight, Rgba, Window, div, prelude::*, px, rgb, rgba};
use kite_sdk::prelude::*;
use kite_sdk::{Extension, ExtensionHost, export_extension};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

fn text_primary() -> Rgba {
    rgb(0xF2F5FB)
}
fn text_muted() -> Rgba {
    rgb(0x8D96AD)
}
fn text_dim() -> Rgba {
    rgb(0x5F6880)
}
fn white(alpha: u8) -> Rgba {
    rgba((0xFFFFFF << 8) | alpha as u32)
}

const CYAN: u32 = 0x22D3EE;
const ROSE: u32 = 0xF472B6;

fn cyan() -> Rgba {
    rgb(CYAN)
}

const PALETTE: [u32; 16] = [
    0x7C9CFF, 0x22D3EE, 0x34D399, 0xFBBF24, 0xFB7185, 0xF472B6, 0xA78BFA, 0x60A5FA, 0x2DD4BF,
    0xF97316, 0xEF4444, 0x84CC16, 0x0EA5E9, 0x8B5CF6, 0xE2E8F0, 0x1E293B,
];

const START_COLOR: u32 = 0x7C9CFF;

// ---------------------------------------------------------------------------
// Color model and conversions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rgb {
    r: u8,
    g: u8,
    b: u8,
}

impl Rgb {
    const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }

    fn as_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    fn as_rgba(self) -> Rgba {
        rgb(self.as_u32())
    }

    fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    fn rgb_css(self) -> String {
        format!("rgb({}, {}, {})", self.r, self.g, self.b)
    }

    /// Returns `(hue 0..360, saturation 0..1, lightness 0..1)`.
    fn hsl(self) -> (f32, f32, f32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let l = (max + min) / 2.0;
        if delta <= 1e-6 {
            return (0.0, 0.0, l);
        }
        let s = delta / (1.0 - (2.0 * l - 1.0).abs());
        let h_raw = if (max - r).abs() < 1e-6 {
            ((g - b) / delta) % 6.0
        } else if (max - g).abs() < 1e-6 {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        let h = (h_raw * 60.0 + 360.0) % 360.0;
        (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
    }

    fn hsl_css(self) -> String {
        let (h, s, l) = self.hsl();
        format!("hsl({:.0}, {:.0}%, {:.0}%)", h.round() % 360.0, pct(s), pct(l))
    }

    /// Returns `(hue 0..360, saturation 0..1, value 0..1)`.
    fn hsv(self) -> (f32, f32, f32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let v = max;
        if delta <= 1e-6 {
            return (0.0, 0.0, v);
        }
        let s = if max <= 1e-6 { 0.0 } else { delta / max };
        let h_raw = if (max - r).abs() < 1e-6 {
            ((g - b) / delta) % 6.0
        } else if (max - g).abs() < 1e-6 {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        let h = (h_raw * 60.0 + 360.0) % 360.0;
        (h, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
    }

    fn hsv_css(self) -> String {
        let (h, s, v) = self.hsv();
        format!("hsv({:.0}, {:.0}%, {:.0}%)", h.round() % 360.0, pct(s), pct(v))
    }

    fn cmyk_css(self) -> String {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let k = 1.0 - max;
        let (c, m, y) = if k >= 1.0 - 1e-6 {
            (0.0, 0.0, 0.0)
        } else {
            (
                (1.0 - r - k) / (1.0 - k),
                (1.0 - g - k) / (1.0 - k),
                (1.0 - b - k) / (1.0 - k),
            )
        };
        format!(
            "cmyk({}%, {}%, {}%, {}%)",
            pct(c.clamp(0.0, 1.0)),
            pct(m.clamp(0.0, 1.0)),
            pct(y.clamp(0.0, 1.0)),
            pct(k.clamp(0.0, 1.0))
        )
    }

    /// Convert `(hue 0..360, saturation 0..1, value 0..1)` back into RGB.
    fn from_hsv(h: f32, s: f32, v: f32) -> Self {
        let h = ((h % 360.0) + 360.0) % 360.0;
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (r1, g1, b1) = match (h / 60.0).floor() as i32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Self {
            r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        }
    }

    /// WCAG relative luminance in `0..1`.
    fn luminance(self) -> f32 {
        fn linear(channel: u8) -> f32 {
            let c = channel as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// WCAG contrast ratio against another colour (`1.0..21.0`).
    fn contrast(self, other: Rgb) -> f32 {
        let a = self.luminance();
        let b = other.luminance();
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }
}

fn pct(value: f32) -> i32 {
    (value * 100.0).round() as i32
}

// ---------------------------------------------------------------------------
// Extension state
// ---------------------------------------------------------------------------

struct ColorExtension {
    host: ExtensionHost,
    color: Rgb,
    /// Which format row was copied most recently (cleared after a short delay).
    copied: Option<&'static str>,
    seed: u64,
}

impl ColorExtension {
    fn reseed() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
    }

    fn random_color(&mut self) -> Rgb {
        // SplitMix64: good enough for picking pleasant random colours.
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let h = (((z & 0xFFFF) as f32) / 65535.0) * 360.0;
        let s = 0.42 + ((((z >> 16) & 0xFFF) as f32) / 4095.0) * 0.45;
        let v = 0.60 + ((((z >> 28) & 0xFFF) as f32) / 4095.0) * 0.38;
        Rgb::from_hsv(h, s, v)
    }

    fn adjust_channel(&mut self, channel: u8, delta: i32) {
        let apply = |value: u8| (value as i32 + delta).clamp(0, 255) as u8;
        match channel {
            0 => self.color.r = apply(self.color.r),
            1 => self.color.g = apply(self.color.g),
            _ => self.color.b = apply(self.color.b),
        }
    }

    fn copy_value(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        self.host.copy_to_clipboard(cx, value);
        self.copied = Some(key);
        self.host.notify(cx);
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = weak.update(cx, |ext, cx| {
                if ext.copied == Some(key) {
                    ext.copied = None;
                    ext.host.notify(cx);
                }
            });
        })
        .detach();
    }
}

impl Extension for ColorExtension {
    fn new(_cx: &mut Context<Self>, host: &ExtensionHost) -> Self {
        Self {
            host: host.clone(),
            color: Rgb::from_hex(START_COLOR),
            copied: None,
            seed: Self::reseed(),
        }
    }

    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = self.color;
        let contrast_white = color.contrast(Rgb::new(255, 255, 255));
        let contrast_black = color.contrast(Rgb::new(0, 0, 0));
        // Pick whichever ink gives the preview text better contrast.
        let dark_text = contrast_black >= contrast_white;
        let fg = if dark_text { rgb(0x0B1020) } else { rgb(0xFFFFFF) };
        let fg_chip = if dark_text { rgba(0x0B102024) } else { rgba(0xFFFFFF26) };

        // ---- Header --------------------------------------------------------
        let header = div()
            .h(px(28.))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().size(px(10.)).rounded_full().bg(color.as_rgba()))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child("色彩工作台"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_dim())
                            .child("HEX · RGB · HSL · HSV · CMYK"),
                    ),
            )
            .child(
                div()
                    .id("color-random")
                    .h(px(28.))
                    .px(px(12.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .bg(white(0x0A))
                    .border_1()
                    .border_color(white(0x16))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_muted())
                    .cursor_pointer()
                    .hover(|style| style.bg(white(0x16)).text_color(text_primary()))
                    .active(|style| style.opacity(0.85))
                    .child("随机配色")
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.color = this.random_color();
                        this.copied = None;
                        this.host.notify(cx);
                    })),
            );

        // ---- Preview -------------------------------------------------------
        let preview = div()
            .h_full()
            .w(px(228.))
            .flex_none()
            .rounded(px(18.))
            .overflow_hidden()
            .border_1()
            .border_color(white(0x1E))
            .bg(color.as_rgba())
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .p(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .h(px(22.))
                                    .px(px(8.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .bg(fg_chip)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("实时预览"),
                            )
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(10.5))
                                    .text_color(fg)
                                    .child(format!(
                                        "白 {:.1} · 黑 {:.1}",
                                        contrast_white, contrast_black
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(23.))
                                    .text_color(fg)
                                    .child(color.hex()),
                            )
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(11.5))
                                    .text_color(fg)
                                    .child(color.rgb_css()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(fg)
                                    .child(format!(
                                        "对比度  白字 {:.1}:1  黑字 {:.1}:1",
                                        contrast_white, contrast_black
                                    )),
                            ),
                    ),
            );

        // ---- Encoded formats (click to copy) -------------------------------
        let formats: [(&'static str, &'static str, String); 5] = [
            ("HEX", "HEX", color.hex()),
            ("RGB", "RGB", color.rgb_css()),
            ("HSL", "HSL", color.hsl_css()),
            ("HSV", "HSV", color.hsv_css()),
            ("CMYK", "CMYK", color.cmyk_css()),
        ];
        let mut format_rows = div().flex().flex_col().gap(px(8.)).w_full();
        for (key, label, value) in formats {
            let copied = self.copied == Some(key);
            let click_value = value.clone();
            format_rows = format_rows.child(
                div()
                    .id(SharedString::from(format!("color-fmt-{key}")))
                    .h(px(44.))
                    .w_full()
                    .px(px(12.))
                    .rounded(px(11.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .bg(if copied { rgba(0x22D3EE1C) } else { white(0x06) })
                    .border_1()
                    .border_color(if copied {
                        rgba(0x22D3EE55)
                    } else {
                        white(0x0C)
                    })
                    .cursor_pointer()
                    .when(!copied, |el| {
                        el.hover(|style| style.bg(white(0x10)).border_color(white(0x1E)))
                    })
                    .active(|style| style.opacity(0.85))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.copy_value(key, click_value.clone(), cx);
                    }))
                    .child(
                        div()
                            .w(px(42.))
                            .flex_none()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if copied { cyan() } else { text_dim() })
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_family("Consolas")
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .truncate()
                            .child(value),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if copied { cyan() } else { text_dim() })
                            .child(if copied { "已复制" } else { "复制" }),
                    ),
            );
        }

        // ---- RGB fine tuning ----------------------------------------------
        let mut channels = div()
            .h(px(40.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_dim())
                    .child("RGB 微调"),
            );
        for (index, label, channel_hex, value) in [
            (0u8, "R", 0xFB7185u32, color.r),
            (1u8, "G", 0x34D399u32, color.g),
            (2u8, "B", 0x7C9CFFu32, color.b),
        ] {
            let dec_id = SharedString::from(format!("color-ch{index}-dec"));
            let inc_id = SharedString::from(format!("color-ch{index}-inc"));
            channels = channels.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(34.))
                    .px(px(6.))
                    .rounded(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .bg(white(0x05))
                    .border_1()
                    .border_color(white(0x0C))
                    .child(
                        div()
                            .flex_none()
                            .w(px(12.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(channel_hex))
                            .child(label),
                    )
                    .child(
                        div()
                            .id(dec_id)
                            .size(px(22.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(white(0x0C))
                            .border_1()
                            .border_color(white(0x10))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_muted())
                            .cursor_pointer()
                            .hover(|style| style.bg(white(0x1A)).text_color(text_primary()))
                            .child("−")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.adjust_channel(index, -8);
                                this.copied = None;
                                this.host.notify(cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(26.))
                            .flex()
                            .justify_center()
                            .font_family("Consolas")
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child(value.to_string()),
                    )
                    .child(
                        div()
                            .id(inc_id)
                            .size(px(22.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(white(0x0C))
                            .border_1()
                            .border_color(white(0x10))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_muted())
                            .cursor_pointer()
                            .hover(|style| style.bg(white(0x1A)).text_color(text_primary()))
                            .child("+")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.adjust_channel(index, 8);
                                this.copied = None;
                                this.host.notify(cx);
                            })),
                    ),
            );
        }

        // ---- Preset palette -------------------------------------------------
        let mut palette_row_a = div().flex().gap(px(6.)).w_full();
        let mut palette_row_b = div().flex().gap(px(6.)).w_full();
        for (index, hex) in PALETTE.into_iter().enumerate() {
            let swatch_color = Rgb::from_hex(hex);
            let selected = swatch_color == color;
            let swatch = div()
                .id(SharedString::from(format!("color-swatch-{hex:06X}")))
                .flex_1()
                .h(px(28.))
                .rounded(px(8.))
                .bg(rgb(hex))
                .border_1()
                .border_color(if selected { white(0xEB) } else { white(0x14) })
                .cursor_pointer()
                .hover(|style| style.border_color(white(0x66)))
                .active(|style| style.opacity(0.85))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.color = swatch_color;
                    this.copied = None;
                    this.host.notify(cx);
                }));
            if index < 8 {
                palette_row_a = palette_row_a.child(swatch);
            } else {
                palette_row_b = palette_row_b.child(swatch);
            }
        }
        let palette = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_dim())
                            .child("预设色板"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(text_dim())
                            .child("点击色块切换颜色"),
                    ),
            )
            .child(palette_row_a)
            .child(palette_row_b);

        let details = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(format_rows)
            .child(channels)
            .child(palette);

        let main = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .gap(px(14.))
            .child(preview)
            .child(details);

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(10.))
            .py(px(8.))
            .child(header)
            .child(main)
    }
}

export_extension! {
    extension: ColorExtension,
    id: "kite.color",
    name: "色彩转换",
    version: "0.2.0",
    author: "Kite",
    description: "色彩编码转换与查看器：HEX / RGB / HSL / HSV / CMYK 实时互转，支持色板、随机配色与对比度预览",
    icon: "icons/palette.svg",
    accent: ROSE,
    commands: [
        {
            keyword: "color",
            keywords: "colour,kitecolor,颜色,取色,调色,配色,色彩,色值,颜色转换,se,ys,ysz,yszh",
            title: "色彩转换",
            subtitle: "HEX / RGB / HSL / HSV / CMYK 转换与预览",
            icon: "icons/palette.svg",
            accent: ROSE,
        }
    ],
}

// ---------------------------------------------------------------------------
// Tests (run with `cargo test -p kite-ext-color`)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_rgb_roundtrip() {
        let color = Rgb::from_hex(0x7C9CFF);
        assert_eq!(color, Rgb::new(124, 156, 255));
        assert_eq!(color.hex(), "#7C9CFF");
        assert_eq!(color.rgb_css(), "rgb(124, 156, 255)");
        assert_eq!(color.as_u32(), 0x7C9CFF);
    }

    #[test]
    fn hsl_hsv_cmyk_formats() {
        let color = Rgb::from_hex(0x7C9CFF);
        assert_eq!(color.hsl_css(), "hsl(225, 100%, 74%)");
        assert_eq!(color.hsv_css(), "hsv(225, 51%, 100%)");
        assert_eq!(color.cmyk_css(), "cmyk(51%, 39%, 0%, 0%)");

        let red = Rgb::new(255, 0, 0);
        assert_eq!(red.hsl_css(), "hsl(0, 100%, 50%)");
        assert_eq!(red.hsv_css(), "hsv(0, 100%, 100%)");
        assert_eq!(red.cmyk_css(), "cmyk(0%, 100%, 100%, 0%)");

        let black = Rgb::new(0, 0, 0);
        assert_eq!(black.hsl_css(), "hsl(0, 0%, 0%)");
        assert_eq!(black.cmyk_css(), "cmyk(0%, 0%, 0%, 100%)");
    }

    #[test]
    fn hsv_roundtrip() {
        let color = Rgb::new(52, 168, 235);
        let (h, s, v) = color.hsv();
        let back = Rgb::from_hsv(h, s, v);
        assert_eq!(back, color);
    }

    #[test]
    fn contrast_ratios() {
        let white = Rgb::new(255, 255, 255);
        let black = Rgb::new(0, 0, 0);
        assert!((white.contrast(black) - 21.0).abs() < 0.01);
        assert!((white.contrast(white) - 1.0).abs() < 0.001);
    }
}
