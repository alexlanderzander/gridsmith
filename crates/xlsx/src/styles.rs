//! Reads xl/styles.xml and theme colours into engine styles.

use crate::xml::*;
use gridsmith_engine::{Border, Borders, Style, Styles};
use quick_xml::events::BytesStart;
use std::collections::HashMap;

fn builtin_format(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 | 6 => "$#,##0;-$#,##0",
        7 | 8 => "$#,##0.00;-$#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 | 38 => "#,##0;(#,##0)",
        39 | 40 => "#,##0.00;(#,##0.00)",
        41 | 42 => "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)",
        43 | 44 => "_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => "General",
    }
}

/// The classic indexed palette (entries 8–63; 0–7 repeat 8–15).
const INDEXED: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000, 0x008000, 0x000080,
    0x808000, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366, 0xFFFFCC, 0xCCFFFF, 0x660066, 0xFF8080,
    0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF, 0xFFFF00, 0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF,
    0xCCFFFF, 0xCCFFCC, 0xFFFF99, 0x99CCFF, 0xFF99CC, 0xCC99FF, 0xFFCC99, 0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00,
    0xFF9900, 0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366, 0x333399,
    0x333333,
];

/// Theme colours in the order cells refer to them.
pub fn read_theme(xml: &str) -> Result<Vec<u32>, String> {
    let mut found: HashMap<String, u32> = HashMap::new();
    let (mut x, mut slot, mut inside) = (Xml::new(xml), String::new(), false);
    loop {
        match x.next()? {
            Ev::Open { tag, .. } => match name(&tag).as_str() {
                "clrScheme" => inside = true,
                "srgbClr" if inside => {
                    if let Some(c) = attr(&tag, "val").and_then(|v| u32::from_str_radix(&v, 16).ok()) {
                        found.entry(slot.clone()).or_insert(c);
                    }
                }
                "sysClr" if inside => {
                    if let Some(c) = attr(&tag, "lastClr").and_then(|v| u32::from_str_radix(&v, 16).ok()) {
                        found.entry(slot.clone()).or_insert(c);
                    }
                }
                n if inside => slot = n.to_string(),
                _ => {}
            },
            Ev::Close(n) if n == "clrScheme" => break,
            Ev::End => break,
            _ => {}
        }
    }
    let order = ["lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"];
    let default = [0xFFFFFF, 0, 0xE7E6E6, 0x44546A, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47, 0x0563C1, 0x954F72];
    Ok(order.iter().zip(default).map(|(k, d)| found.get(*k).copied().unwrap_or(d)).collect())
}

/// Lightens (tint > 0) or darkens a colour the way Office does, by changing HSL lightness.
fn tint(rgb: u32, t: f64) -> u32 {
    let ch = |s: u32| ((rgb >> s) & 255) as f64 / 255.0;
    let (r, g, b) = (ch(16), ch(8), ch(0));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let l = if t < 0.0 { l * (1.0 + t) } else { l + (1.0 - l) * t }.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f64| ((v + m) * 255.0).round() as u32;
    (to(r) << 16) | (to(g) << 8) | to(b)
}

fn color(tag: &BytesStart, theme: &[u32]) -> Option<String> {
    if flag(tag, "auto", false) {
        return None;
    }
    let base = if let Some(rgb) = attr(tag, "rgb") {
        u32::from_str_radix(rgb.get(rgb.len().saturating_sub(6)..)?, 16).ok()?
    } else if let Some(i) = attr_num::<usize>(tag, "theme") {
        *theme.get(i)?
    } else {
        let i = attr_num::<usize>(tag, "indexed")?;
        *INDEXED.get(if i < 8 { i } else { i - 8 })?
    };
    let t: f64 = attr_num(tag, "tint").unwrap_or(0.0);
    Some(format!("#{:06x}", if t == 0.0 { base } else { tint(base, t) }))
}

fn border_style(s: &str) -> Option<&'static str> {
    Some(match s {
        "none" => return None,
        "medium" => "medium",
        "thick" => "thick",
        "double" => "double",
        "dashed" | "mediumDashed" | "dashDot" | "mediumDashDot" | "slantDashDot" => "dashed",
        "dotted" | "hair" | "dashDotDot" | "mediumDashDotDot" => "dotted",
        _ => "thin",
    })
}

/// Adds the file's styles to `styles`; the result maps Excel's style index to ours.
pub fn read_styles(xml: &str, theme: &[u32], styles: &mut Styles) -> Result<Vec<u32>, String> {
    let (mut fonts, mut fills, mut borders): (Vec<Style>, Vec<Option<String>>, Vec<Borders>) = Default::default();
    let mut formats: HashMap<u32, String> = HashMap::new();
    let mut map = Vec::new();
    // Which top-level list we're in; differential styles (dxfs) reuse the same tags.
    let mut section = String::new();
    let mut solid = false;
    let (mut edge, mut edge_style) = (String::new(), None::<&'static str>);
    let mut pending: Option<Style> = None;
    let mut x = Xml::new(xml);
    loop {
        match x.next()? {
            Ev::Open { tag, empty } => {
                let n = name(&tag);
                match (section.as_str(), n.as_str()) {
                    ("", "fonts" | "fills" | "borders" | "cellXfs" | "numFmts" | "dxfs" | "cellStyleXfs") if !empty => {
                        section = n
                    }
                    ("numFmts", "numFmt") => {
                        if let (Some(id), Some(code)) = (attr_num(&tag, "numFmtId"), attr(&tag, "formatCode")) {
                            formats.insert(id, code.chars().take(255).collect());
                        }
                    }
                    ("fonts", "font") => fonts.push(Style::default()),
                    ("fonts", t) => {
                        let Some(f) = fonts.last_mut() else { continue };
                        match t {
                            "b" => f.bold = flag(&tag, "val", true),
                            "i" => f.italic = flag(&tag, "val", true),
                            "strike" => f.strike = flag(&tag, "val", true),
                            "u" => f.underline = attr(&tag, "val").as_deref() != Some("none"),
                            "sz" => f.size = attr_num(&tag, "val").unwrap_or(11.0f64).clamp(1.0, 409.0),
                            "name" => f.font = attr(&tag, "val").unwrap_or_default().chars().take(64).collect(),
                            // Theme colour 1 is ordinary black text.
                            "color" if attr(&tag, "theme").as_deref() == Some("1") && attr(&tag, "tint").is_none() => {}
                            "color" => f.color = color(&tag, theme),
                            _ => {}
                        }
                    }
                    ("fills", "fill") => fills.push(None),
                    ("fills", "patternFill") => solid = !matches!(attr(&tag, "patternType").as_deref(), None | Some("none")),
                    ("fills", "fgColor") if solid => {
                        if let Some(f) = fills.last_mut() {
                            *f = color(&tag, theme);
                        }
                    }
                    ("borders", "border") => borders.push(Borders::default()),
                    ("borders", "color") => {
                        if let (Some(b), Some(style)) = (borders.last_mut(), edge_style) {
                            let c = color(&tag, theme).unwrap_or("#000000".into());
                            set_edge(b, &edge, style, c);
                        }
                    }
                    ("borders", t) => {
                        edge = t.to_string();
                        edge_style = attr(&tag, "style").as_deref().and_then(border_style);
                        if let (Some(b), Some(style)) = (borders.last_mut(), edge_style) {
                            set_edge(b, t, style, "#000000".into());
                        }
                    }
                    ("cellXfs", "xf") => {
                        let at = |k: &str| attr_num::<usize>(&tag, k).unwrap_or(0);
                        let mut s = fonts.get(at("fontId")).cloned().unwrap_or_default();
                        s.fill = fills.get(at("fillId")).cloned().flatten();
                        s.borders = borders.get(at("borderId")).cloned().unwrap_or_default();
                        let id = at("numFmtId") as u32;
                        s.num_fmt = formats.get(&id).cloned().unwrap_or_else(|| builtin_format(id).into());
                        if empty {
                            map.push(styles.add(s));
                        } else {
                            pending = Some(s);
                        }
                    }
                    ("cellXfs", "alignment") => {
                        if let Some(s) = &mut pending {
                            s.align = match attr(&tag, "horizontal").as_deref() {
                                Some("left" | "justify" | "fill") => Some("left".into()),
                                Some("center" | "centerContinuous" | "distributed") => Some("center".into()),
                                Some("right") => Some("right".into()),
                                _ => None,
                            };
                            s.valign = match attr(&tag, "vertical").as_deref() {
                                Some("top") => Some("top".into()),
                                Some("center") => Some("middle".into()),
                                _ => None,
                            };
                            s.wrap = flag(&tag, "wrapText", false);
                        }
                    }
                    _ => {}
                }
            }
            Ev::Close(n) => {
                if n == "xf" {
                    if let Some(s) = pending.take() {
                        map.push(styles.add(s));
                    }
                } else if n == section {
                    section.clear();
                }
            }
            Ev::End => return Ok(map),
            Ev::Text(_) => {}
        }
    }
}

fn set_edge(b: &mut Borders, edge: &str, style: &str, color: String) {
    let v = Some(Border { style: style.into(), color });
    match edge {
        "left" | "start" => b.left = v,
        "right" | "end" => b.right = v,
        "top" => b.top = v,
        "bottom" => b.bottom = v,
        _ => {}
    }
}
