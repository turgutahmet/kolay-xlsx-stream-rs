//! Rust half of `tools/crosscheck/crosscheck.php`.
//!
//!     cargo run --example crosscheck -- write <path>   # reference workbook
//!     cargo run --example crosscheck -- read  <path>   # same JSON as the PHP reader prints

use std::fs::File;

use calamine::{Data, Reader, Xlsx};
use kolay_xlsx_stream::archive::XlsxArchive;
use kolay_xlsx_stream::{XlsxWriter, row};

const ROWS: u32 = 50_000;
const PROBES: [u32; 5] = [2, 9_999, 10_001, 25_001, 50_001];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (cmd, path) = (
        args.get(1).map(String::as_str),
        args.get(2).ok_or("usage: <write|read> <path>")?,
    );
    match cmd {
        Some("write") => {
            let mut w = XlsxWriter::new(std::io::BufWriter::new(File::create(path)?));
            w.with_random_access_index(10_000)?;
            w.start(["id", "name", "amount", "active"])?;
            for i in 1..=ROWS {
                w.write_row(row![i, format!("user-{i}"), i as f64 * 1.25, i % 3 == 0])?;
            }
            w.finish()?;
        }
        Some("read") => {
            let index = XlsxArchive::open(File::open(path)?)?
                .index()?
                .ok_or("no KXSI index")?;
            let mut wb: Xlsx<_> = calamine::open_workbook(path)?;
            let range = wb.worksheet_range_at(0).ok_or("no sheet")??;
            let rows: Vec<String> = PROBES
                .iter()
                .map(|&n| {
                    let cells: Vec<String> = range
                        .rows()
                        .nth(n as usize - 1)
                        .map(|r| {
                            r.iter()
                                .map(|c| match c {
                                    Data::Float(f) if f.fract() == 0.0 => format!("{}", *f as i64),
                                    Data::Float(f) => format!("{f}"),
                                    Data::Int(i) => i.to_string(),
                                    Data::Bool(b) => (*b as u8).to_string(),
                                    Data::String(s) => format!("\"{s}\""),
                                    other => format!("\"{other}\""),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    format!("        \"{n}\": [{}]", cells.join(", "))
                })
                .collect();
            println!(
                "{{\n    \"row_count\": {},\n    \"rows\": {{\n{}\n    }}\n}}",
                index.sheets[0].total_rows,
                rows.join(",\n")
            );
        }
        _ => return Err("usage: <write|read> <path>".into()),
    }
    Ok(())
}
