//! Header / row styles and number formats (`xl/styles.xml`).

use crate::error::{Error, Result};
use crate::xml::push_escaped;

/// Built-in style index 1: `yyyy-mm-dd hh:mm:ss`, the fallback for date cells.
pub(crate) const STYLE_DATETIME: u32 = 1;
const CUSTOM_NUMFMT_START: u32 = 164;

/// Named number-format presets accepted by
/// [`XlsxWriter::set_column_format`](crate::XlsxWriter::set_column_format).
pub const PRESETS: &[(&str, &str)] = &[
    ("date", "yyyy-mm-dd"),
    ("datetime", "yyyy-mm-dd hh:mm:ss"),
    ("datetime_iso", "yyyy-mm-dd\"T\"hh:mm:ss"),
    ("time", "hh:mm:ss"),
    ("integer", "#,##0"),
    ("decimal", "#,##0.00"),
    ("percent", "0.00%"),
    ("currency_try", "#,##0.00\\ ₺"),
    ("currency_usd", "$#,##0.00"),
    ("currency_eur", "€#,##0.00"),
    ("currency_gbp", "£#,##0.00"),
];

/// Font and fill for a header row or a highlighted data row.
///
/// ```
/// use kolay_xlsx_stream::Style;
/// let header = Style::new().bold().color("#FFFFFF").fill("#4F81BD");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    pub(crate) bold: bool,
    pub(crate) color: Option<String>,
    pub(crate) fill: Option<String>,
    pub(crate) size: u32,
    pub(crate) font: String,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            bold: false,
            color: None,
            fill: None,
            size: 11,
            font: "Calibri".into(),
        }
    }
}

impl Style {
    /// Calibri 11, no fill.
    pub fn new() -> Self {
        Self::default()
    }
    /// Bold text.
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    /// Font color as a 6-digit hex string (`"#FFFFFF"` or `"FFFFFF"`).
    pub fn color(mut self, hex: impl Into<String>) -> Self {
        self.color = Some(hex.into());
        self
    }
    /// Solid background fill as a 6-digit hex string.
    pub fn fill(mut self, hex: impl Into<String>) -> Self {
        self.fill = Some(hex.into());
        self
    }
    /// Font size in points.
    pub fn size(mut self, size: u32) -> Self {
        self.size = size;
        self
    }
    /// Font family name.
    pub fn font(mut self, name: impl Into<String>) -> Self {
        self.font = name.into();
        self
    }
}

/// Handle to a registered row style; pass it to
/// [`XlsxWriter::write_styled_row`](crate::XlsxWriter::write_styled_row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StyleId(pub(crate) u32);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Font {
    bold: bool,
    color: Option<String>,
    size: u32,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Xf {
    num_fmt_id: u32,
    font_id: u32,
    fill_id: u32,
    apply_number_format: bool,
    apply_font: bool,
    apply_fill: bool,
}

/// Deduplicating registry behind `xl/styles.xml`; mirrors the PHP
/// `StyleRegistry` so the same calls produce the same ids and bytes.
#[derive(Debug, Clone)]
pub(crate) struct StyleRegistry {
    custom_num_fmts: Vec<(String, u32)>,
    fonts: Vec<Font>,
    fills: Vec<Option<String>>,
    cell_xfs: Vec<Xf>,
}

impl StyleRegistry {
    pub(crate) fn new() -> Self {
        Self {
            custom_num_fmts: vec![("yyyy-mm-dd hh:mm:ss".into(), 164)],
            fonts: vec![Font {
                bold: false,
                color: None,
                size: 11,
                name: "Calibri".into(),
            }],
            fills: vec![None, None],
            cell_xfs: vec![
                Xf {
                    num_fmt_id: 0,
                    font_id: 0,
                    fill_id: 0,
                    apply_number_format: false,
                    apply_font: false,
                    apply_fill: false,
                },
                Xf {
                    num_fmt_id: 164,
                    font_id: 0,
                    fill_id: 0,
                    apply_number_format: true,
                    apply_font: false,
                    apply_fill: false,
                },
            ],
        }
    }

    /// Preset name or raw format code → cellXfs id.
    pub(crate) fn register_column_format(
        &mut self,
        preset_or_code: &str,
        raw: bool,
    ) -> Result<u32> {
        let preset = PRESETS
            .iter()
            .find(|(n, _)| *n == preset_or_code)
            .map(|(_, c)| *c);
        let code = if raw {
            preset_or_code
        } else {
            preset.unwrap_or(preset_or_code)
        };
        if !raw
            && preset.is_none()
            && !preset_or_code.is_empty()
            && preset_or_code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
            && !preset_or_code
                .bytes()
                .all(|b| matches!(b, b'd' | b'm' | b'y' | b'h' | b's'))
        {
            let names: Vec<&str> = PRESETS.iter().map(|(n, _)| *n).collect();
            return Err(Error::InvalidOption(format!(
                "unknown format preset '{preset_or_code}'. Available presets: {}. To use a raw Excel \
                 format code, pass the code itself (e.g. \"#,##0.00\") or use set_column_format_raw().",
                names.join(", ")
            )));
        }
        let num_fmt_id = self.resolve_num_fmt(code);
        Ok(self.resolve_xf(Xf {
            num_fmt_id,
            font_id: 0,
            fill_id: 0,
            apply_number_format: true,
            apply_font: false,
            apply_fill: false,
        }))
    }

    pub(crate) fn register_builtin_num_fmt(&mut self, id: u32) -> u32 {
        self.resolve_xf(Xf {
            num_fmt_id: id,
            font_id: 0,
            fill_id: 0,
            apply_number_format: true,
            apply_font: false,
            apply_fill: false,
        })
    }

    pub(crate) fn register_style(&mut self, style: &Style) -> Result<u32> {
        if let Some(c) = &style.color {
            assert_hex(c, "color")?;
        }
        if let Some(c) = &style.fill {
            assert_hex(c, "fill")?;
        }
        let font_id = self.resolve_font(Font {
            bold: style.bold,
            color: style.color.clone(),
            size: style.size,
            name: style.font.clone(),
        });
        let fill_id = match &style.fill {
            Some(c) => self.resolve_fill(c),
            None => 0,
        };
        Ok(self.resolve_xf(Xf {
            num_fmt_id: 0,
            font_id,
            fill_id,
            apply_number_format: false,
            apply_font: font_id > 0,
            apply_fill: fill_id > 0,
        }))
    }

    /// Row style (font/fill) combined with a column's number format.
    pub(crate) fn merge_row_with_column(&mut self, row: u32, col: u32) -> u32 {
        let (Some(r), Some(c)) = (
            self.cell_xfs.get(row as usize).copied(),
            self.cell_xfs.get(col as usize).copied(),
        ) else {
            return if self.cell_xfs.get(row as usize).is_none() {
                col
            } else {
                row
            };
        };
        self.resolve_xf(Xf {
            num_fmt_id: c.num_fmt_id,
            font_id: r.font_id,
            fill_id: r.fill_id,
            apply_number_format: c.apply_number_format,
            apply_font: r.apply_font,
            apply_fill: r.apply_fill,
        })
    }

    pub(crate) fn to_xml(&self) -> String {
        let mut x = String::with_capacity(1024);
        x.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
        x.push_str(
            r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );
        if !self.custom_num_fmts.is_empty() {
            x.push_str(&format!(
                r#"<numFmts count="{}">"#,
                self.custom_num_fmts.len()
            ));
            for (code, id) in &self.custom_num_fmts {
                x.push_str(&format!(r#"<numFmt numFmtId="{id}" formatCode=""#));
                push_escaped(&mut x, code);
                x.push_str(r#""/>"#);
            }
            x.push_str("</numFmts>");
        }
        x.push_str(&format!(r#"<fonts count="{}">"#, self.fonts.len()));
        for f in &self.fonts {
            x.push_str(&format!(r#"<font><sz val="{}"/>"#, f.size));
            if f.bold {
                x.push_str("<b/>");
            }
            if let Some(c) = &f.color {
                x.push_str(&format!(
                    r#"<color rgb="FF{}"/>"#,
                    c.trim_start_matches('#')
                ));
            }
            x.push_str(r#"<name val=""#);
            push_escaped(&mut x, &f.name);
            x.push_str(r#""/></font>"#);
        }
        x.push_str("</fonts>");
        x.push_str(&format!(r#"<fills count="{}">"#, self.fills.len()));
        x.push_str(r#"<fill><patternFill patternType="none"/></fill>"#);
        x.push_str(r#"<fill><patternFill patternType="gray125"/></fill>"#);
        for fill in self.fills.iter().skip(2) {
            let c = fill.as_deref().unwrap_or("");
            x.push_str(&format!(
                r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{}"/></patternFill></fill>"#,
                c.trim_start_matches('#')
            ));
        }
        x.push_str("</fills>");
        x.push_str(r#"<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>"#);
        x.push_str(&format!(r#"<cellXfs count="{}">"#, self.cell_xfs.len()));
        for xf in &self.cell_xfs {
            x.push_str(&format!(
                r#"<xf numFmtId="{}" fontId="{}" fillId="{}" borderId="0" xfId="0""#,
                xf.num_fmt_id, xf.font_id, xf.fill_id
            ));
            if xf.apply_number_format {
                x.push_str(r#" applyNumberFormat="1""#);
            }
            if xf.apply_font {
                x.push_str(r#" applyFont="1""#);
            }
            if xf.apply_fill {
                x.push_str(r#" applyFill="1""#);
            }
            x.push_str("/>");
        }
        x.push_str("</cellXfs></styleSheet>");
        x
    }

    fn resolve_num_fmt(&mut self, code: &str) -> u32 {
        if let Some((_, id)) = self.custom_num_fmts.iter().find(|(c, _)| c == code) {
            return *id;
        }
        let id = CUSTOM_NUMFMT_START + self.custom_num_fmts.len() as u32;
        self.custom_num_fmts.push((code.to_owned(), id));
        id
    }

    fn resolve_xf(&mut self, xf: Xf) -> u32 {
        if let Some(i) = self.cell_xfs.iter().position(|e| *e == xf) {
            return i as u32;
        }
        self.cell_xfs.push(xf);
        self.cell_xfs.len() as u32 - 1
    }

    fn resolve_font(&mut self, font: Font) -> u32 {
        if let Some(i) = self.fonts.iter().position(|e| *e == font) {
            return i as u32;
        }
        self.fonts.push(font);
        self.fonts.len() as u32 - 1
    }

    fn resolve_fill(&mut self, color: &str) -> u32 {
        let color = color.trim_start_matches('#');
        if let Some(i) = self
            .fills
            .iter()
            .enumerate()
            .skip(2)
            .position(|(_, e)| e.as_deref().map(|c| c.trim_start_matches('#')) == Some(color))
        {
            return (i + 2) as u32;
        }
        self.fills.push(Some(color.to_owned()));
        self.fills.len() as u32 - 1
    }
}

fn assert_hex(v: &str, option: &str) -> Result<()> {
    let h = v.strip_prefix('#').unwrap_or(v);
    if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(Error::InvalidOption(format!(
            "style option '{option}' must be a 6-character hex color (e.g. '#4F81BD'); got: {v}"
        )))
    }
}

/// Minimum auto-width (characters) for a column formatted with `name`.
pub(crate) fn min_width_for_format(name: Option<&str>) -> u32 {
    match name {
        Some("date") => 12,
        Some("datetime" | "datetime_iso") => 20,
        Some("time") => 10,
        Some("currency_try" | "currency_usd" | "currency_eur" | "currency_gbp") => 14,
        Some("percent") => 10,
        Some("decimal" | "integer") => 14,
        Some("builtin:1" | "builtin:2" | "builtin:3" | "builtin:5") => 14,
        Some("builtin:9" | "builtin:10") => 10,
        Some("builtin:11") => 11,
        Some("builtin:12") => 10,
        Some("builtin:14") => 12,
        Some("builtin:15") => 13,
        Some("builtin:18") => 11,
        Some("builtin:20") => 10,
        Some("builtin:22") => 20,
        _ => 0,
    }
}
