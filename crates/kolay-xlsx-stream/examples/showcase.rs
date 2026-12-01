//! Writes a workbook that uses every writer feature — handy for opening in
//! Excel / LibreOffice / Numbers after a change.
//!
//!     cargo run --example showcase -- showcase.xlsx [--shared] [--compact]

use std::fs::File;
use std::io::BufWriter;

use kolay_xlsx_stream::{ExcelDateTime, Style, XlsxWriter, row};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).map(String::as_str).unwrap_or("showcase.xlsx");
    let mut w = XlsxWriter::new(BufWriter::new(File::create(path)?));
    if args.iter().any(|a| a == "--shared") {
        w.shared_strings(1000)?;
    }
    if args.iter().any(|a| a == "--compact") {
        w.compact(true)?;
    }
    w.with_random_access_index(100)?.with_column_stats([1, 4])?;
    w.set_header_style(Style::new().bold().color("#FFFFFF").fill("#4F81BD"))?;
    let highlight = w.register_row_style(Style::new().fill("#FFF2CC").bold())?;
    w.set_column_format(4, "currency_try")?;
    w.set_column_format(5, "date")?;
    w.set_column_format(6, "percent")?;
    w.freeze_first_row()?
        .auto_filter(true)?
        .auto_column_width(true)?;
    w.sheet_name("Çalışanlar")?;
    w.start([
        "ID",
        "Ad Soyad",
        "Departman",
        "Maaş",
        "Başlangıç",
        "Prim",
        "Aktif",
        "Not",
    ])?;
    let depts = ["Mühendislik", "Satış", "Finans", "Destek", "İK"];
    for i in 1..=250u32 {
        let r = row![
            i,
            format!("Çalışan {i}"),
            depts[(i % 5) as usize],
            25_000.0 + (i % 40) as f64 * 1_250.5,
            ExcelDateTime::from_ymd(2020 + (i % 5) as i32, 1 + i % 12, 1 + i % 28).unwrap(),
            (i % 20) as f64 / 100.0,
            i % 3 != 0,
            if i % 7 == 0 {
                Some("  boşluklu & <özel> \"metin\"  ")
            } else {
                None
            }
        ];
        if i % 25 == 0 {
            w.write_styled_row(r, highlight)?
        } else {
            w.write_row(r)?
        }
    }
    w.clear_column_formats()?;
    w.new_sheet("Departmanlar", Some(["Departman", "Kişi"]))?;
    for d in depts {
        w.write_row(row![d, 50])?;
    }
    let s = w.finish()?;
    println!(
        "{path}: {} bytes, {} rows, {} sheets",
        s.bytes, s.rows, s.sheets
    );
    Ok(())
}
