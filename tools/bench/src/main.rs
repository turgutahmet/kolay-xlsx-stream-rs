//! Write benchmark. One process per case so peak RSS is per case:
//!
//!     cargo run --release -- <case> <rows> <out.xlsx>
//!
//! cases: kolay, kolay-compact, kolay-indexed, kolay-shared, kolay-l1, kolay-compact-l1, xlsxwriter-cm, hypaxel

use std::fs::File;
use std::io::BufWriter;
use std::time::Instant;

use kolay_xlsx_stream::{ExcelDateTime, XlsxWriter, row};

const DEPTS: [&str; 5] = ["Engineering", "Sales", "Finance", "Support", "People"];

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (case, rows, out) = (a[1].as_str(), a[2].parse::<u32>().unwrap(), &a[3]);
    let base = ExcelDateTime::from_ymd(2024, 1, 1).unwrap().serial();
    let t = Instant::now();
    match case {
        "hypaxel" => {
            use hypaxel::{Style, Styled};
            let epoch = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
            let mut writer = hypaxel::XlsxWriter::new(BufWriter::with_capacity(256 * 1024, File::create(out).unwrap()));
            let date = writer.add_style(&Style::new().num_format("yyyy-mm-dd hh:mm:ss"));
            {
                let mut sheet = writer.add_worksheet("Report").unwrap();
                sheet.add_row(("id", "name", "department", "salary", "active", "joined")).unwrap();
                for i in 1..=rows {
                    let joined = epoch + chrono::Duration::days((i % 3650) as i64);
                    sheet
                        .add_row((
                            i,
                            format!("Employee {i}"),
                            DEPTS[(i % 5) as usize],
                            30_000.0 + (i % 1000) as f64 * 12.5,
                            i % 3 != 0,
                            Styled(joined, date),
                        ))
                        .unwrap();
                }
            }
            writer.finish().unwrap();
        }
        "xlsxwriter-cm" => {
            use rust_xlsxwriter::{ExcelDateTime as XDate, Format, Workbook};
            let mut wb = Workbook::new();
            let date = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");
            let ws = wb.add_worksheet_with_constant_memory();
            for (c, h) in ["id", "name", "department", "salary", "active", "joined"]
                .iter()
                .enumerate()
            {
                ws.write_string(0, c as u16, *h).unwrap();
            }
            for i in 1..=rows {
                let r = i;
                ws.write_number(r, 0, i as f64).unwrap();
                ws.write_string(r, 1, format!("Employee {i}")).unwrap();
                ws.write_string(r, 2, DEPTS[(i % 5) as usize]).unwrap();
                ws.write_number(r, 3, 30_000.0 + (i % 1000) as f64 * 12.5)
                    .unwrap();
                ws.write_boolean(r, 4, i % 3 != 0).unwrap();
                let d = XDate::from_serial_datetime(base + (i % 3650) as f64).unwrap();
                ws.write_datetime_with_format(r, 5, &d, &date).unwrap();
            }
            wb.save(out).unwrap();
        }
        _ => {
            let mut w = XlsxWriter::new(BufWriter::with_capacity(
                256 * 1024,
                File::create(out).unwrap(),
            ));
            match case {
                "kolay" => {}
                "kolay-compact" => {
                    w.compact(true).unwrap();
                }
                "kolay-indexed" => {
                    w.with_random_access_index(10_000).unwrap();
                }
                "kolay-compact-l1" => {
                    w.compact(true).unwrap().compression_level(1).unwrap();
                }
                "kolay-l1" => {
                    w.compression_level(1).unwrap();
                }
                "kolay-shared" => {
                    w.shared_strings(500_000).unwrap();
                }
                other => panic!("unknown case {other}"),
            }
            w.start(["id", "name", "department", "salary", "active", "joined"])
                .unwrap();
            for i in 1..=rows {
                w.write_row(row![
                    i,
                    format!("Employee {i}"),
                    DEPTS[(i % 5) as usize],
                    30_000.0 + (i % 1000) as f64 * 12.5,
                    i % 3 != 0,
                    ExcelDateTime::from_serial(base + (i % 3650) as f64)
                ])
                .unwrap();
            }
            w.finish().unwrap();
        }
    }
    let secs = t.elapsed().as_secs_f64();
    let size = std::fs::metadata(out).unwrap().len();
    println!(
        "{case}\t{rows}\t{secs:.2}s\t{:.0} rows/s\t{:.1} MB",
        rows as f64 / secs,
        size as f64 / 1e6
    );
}
