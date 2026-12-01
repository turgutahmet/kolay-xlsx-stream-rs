//! Files written here are read back by an independent reader (calamine).

use std::io::Cursor;

use calamine::{Data, Reader, Xlsx};
use kolay_xlsx_stream::archive::XlsxArchive;
use kolay_xlsx_stream::{Cell, Error, ExcelDateTime, Style, XlsxWriter, row};

fn read_all(bytes: Vec<u8>) -> Vec<(String, Vec<Vec<Data>>)> {
    let mut wb: Xlsx<_> = Xlsx::new(Cursor::new(bytes)).expect("calamine opens the file");
    let names = wb.sheet_names().to_vec();
    names
        .into_iter()
        .map(|n| {
            let range = wb.worksheet_range(&n).unwrap();
            (n, range.rows().map(|r| r.to_vec()).collect())
        })
        .collect()
}

fn s(v: &str) -> Data {
    Data::String(v.into())
}

#[test]
fn values_types_and_escaping_survive() {
    for compact in [false, true] {
        for shared in [false, true] {
            let mut w = XlsxWriter::new(Vec::new());
            w.compact(compact).unwrap();
            if shared {
                w.shared_strings(100).unwrap();
            }
            w.start(["int", "float", "text", "bool", "empty", "date"])
                .unwrap();
            let date = ExcelDateTime::from_ymd_hms(2024, 2, 29, 12, 0, 0).unwrap();
            w.write_row(row![1, 1.5, "a & b <c> \"q\" 'x'", true, None::<i32>, date])
                .unwrap();
            w.write_row(row![-7, 0.1 + 0.2, "  padded\t", false, "", date])
                .unwrap();
            w.write_row(row![i64::MAX, 1e25, "çğıöşü ✓ 日本", true, (), date])
                .unwrap();
            w.write_row(row![
                0,
                f64::NAN,
                "ctrl\u{1}chars",
                false,
                Cell::Empty,
                date
            ])
            .unwrap();
            w.finish().unwrap();

            let sheets = read_all(w.into_inner());
            assert_eq!(sheets.len(), 1);
            let (name, rows) = &sheets[0];
            assert_eq!(name, "Report");
            assert_eq!(
                rows[0],
                vec![
                    s("int"),
                    s("float"),
                    s("text"),
                    s("bool"),
                    s("empty"),
                    s("date")
                ]
            );
            assert_eq!(rows[1][0], Data::Float(1.0));
            assert_eq!(rows[1][1], Data::Float(1.5));
            assert_eq!(rows[1][2], s("a & b <c> \"q\" 'x'"));
            assert_eq!(rows[1][3], Data::Bool(true));
            assert_eq!(rows[1][4], Data::Empty);
            match &rows[1][5] {
                Data::DateTime(d) => assert_eq!(d.as_f64(), 45351.5),
                other => panic!("expected a date, got {other:?}"),
            }
            assert_eq!(
                rows[2][1],
                Data::Float(0.1 + 0.2),
                "full float precision is kept"
            );
            assert_eq!(
                rows[2][2],
                s("  padded\t"),
                "xml:space=preserve keeps the padding"
            );
            assert_eq!(rows[3][0], Data::Float(i64::MAX as f64));
            assert_eq!(rows[3][1], Data::Float(1e25));
            assert_eq!(rows[3][2], s("çğıöşü ✓ 日本"));
            assert_eq!(rows[4][1], Data::Empty, "NaN is written as an empty cell");
            assert_eq!(
                rows[4][2],
                s("ctrlchars"),
                "XML-invalid control bytes are dropped"
            );
        }
    }
}

#[test]
fn multi_sheet_styles_and_layout() {
    let mut w = XlsxWriter::new(Vec::new());
    w.set_header_style(Style::new().bold().color("#FFFFFF").fill("#4F81BD"))
        .unwrap();
    let highlight = w.register_row_style(Style::new().fill("FFF2CC")).unwrap();
    w.set_column_format(2, "currency_try").unwrap();
    w.set_column_format(3, "date").unwrap();
    w.freeze_first_row()
        .unwrap()
        .auto_filter(true)
        .unwrap()
        .auto_column_width(true)
        .unwrap();
    w.sheet_name("Çalışanlar: 2024/Q1").unwrap();
    w.start(["name", "salary", "start"]).unwrap();
    w.write_row(row![
        "Ada",
        1200.5,
        ExcelDateTime::from_ymd(2024, 1, 15).unwrap()
    ])
    .unwrap();
    w.write_styled_row(
        row!["Grace", 990, ExcelDateTime::from_ymd(2023, 6, 1).unwrap()],
        highlight,
    )
    .unwrap();
    w.clear_column_formats().unwrap();
    w.new_sheet("Departments", Some(["id", "title"])).unwrap();
    w.write_row(row![1, "R&D"]).unwrap();
    let summary = w.finish().unwrap();
    assert_eq!(summary.rows, 3);
    assert_eq!(summary.sheets, 2);
    let bytes = w.into_inner();

    let sheets = read_all(bytes.clone());
    assert_eq!(
        sheets[0].0, "Çalışanlar_ 2024_Q1",
        "invalid sheet-name characters are replaced"
    );
    assert_eq!(sheets[0].1[2][1], Data::Float(990.0));
    assert_eq!(sheets[1].0, "Departments");
    assert_eq!(
        sheets[1].1,
        vec![vec![s("id"), s("title")], vec![Data::Float(1.0), s("R&D")]]
    );

    let mut ar = XlsxArchive::open(Cursor::new(bytes)).unwrap();
    let styles = String::from_utf8(ar.read_entry("xl/styles.xml").unwrap()).unwrap();
    assert!(styles.contains(r##"formatCode="#,##0.00\ ₺""##), "{styles}");
    assert!(styles.contains(r#"<fgColor rgb="FF4F81BD"/>"#));
    let sheet1 = String::from_utf8(ar.read_entry("xl/worksheets/sheet1.xml").unwrap()).unwrap();
    assert!(
        sheet1.contains(
            r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#
        )
    );
    assert!(sheet1.contains(r#"<autoFilter ref="A1:C3"/>"#));
    assert!(sheet1.contains(r#"<col min="2" max="2" width="14" customWidth="1"/>"#));
}

#[test]
fn shared_strings_dedupe_and_cap() {
    let mut w = XlsxWriter::new(Vec::new());
    w.shared_strings(2).unwrap();
    w.start(["status"]).unwrap();
    for v in ["open", "closed", "open", "pending", "open"] {
        w.write_row([v]).unwrap();
    }
    w.finish().unwrap();
    let bytes = w.into_inner();
    let mut ar = XlsxArchive::open(Cursor::new(bytes.clone())).unwrap();
    let sst = String::from_utf8(ar.read_entry("xl/sharedStrings.xml").unwrap()).unwrap();
    assert!(sst.contains(r#"count="4" uniqueCount="2""#), "{sst}");
    let rows = &read_all(bytes)[0].1;
    let col: Vec<Data> = rows.iter().skip(1).map(|r| r[0].clone()).collect();
    assert_eq!(
        col,
        vec![s("open"), s("closed"), s("open"), s("pending"), s("open")],
        "past the cap, strings go inline"
    );
}

#[test]
fn local_and_central_timestamps_agree_even_when_the_clock_moves() {
    // A sheet that takes longer than the 2-second DOS clock resolution used to
    // get its local-header time at open and its central-directory time at
    // finish; strict readers (zip-rs, hence calamine) reject the mismatch.
    let mut w = XlsxWriter::new(Vec::new());
    w.timestamp(1_700_000_000).unwrap();
    w.start(["n"]).unwrap();
    w.write_row([1]).unwrap();
    w.timestamp(1_700_000_000 + 3_600).unwrap(); // an hour "passes" mid-sheet
    w.write_row([2]).unwrap();
    w.finish().unwrap();
    assert_eq!(read_all(w.into_inner())[0].1.len(), 3);
}

#[test]
fn finish_flushes_a_buffered_sink() {
    // The file must be complete as soon as finish() returns, while the
    // writer (and its BufWriter) is still alive.
    let path = std::env::temp_dir().join(format!("kxs-flush-{}.xlsx", std::process::id()));
    let mut w = XlsxWriter::new(std::io::BufWriter::with_capacity(
        1 << 20,
        std::fs::File::create(&path).unwrap(),
    ));
    w.start(["n"]).unwrap();
    for i in 0..100 {
        w.write_row([i]).unwrap();
    }
    w.finish().unwrap();
    let on_disk = std::fs::read(&path).unwrap();
    assert_eq!(on_disk.len() as u64, w.bytes_written());
    assert_eq!(read_all(on_disk)[0].1.len(), 101);
    drop(w);
    std::fs::remove_file(path).ok();
}

#[test]
fn header_only_and_empty_exports_are_valid() {
    let mut w = XlsxWriter::new(Vec::new());
    w.start(["a", "b"]).unwrap();
    w.finish().unwrap();
    assert_eq!(read_all(w.into_inner())[0].1, vec![vec![s("a"), s("b")]]);

    let mut w = XlsxWriter::new(Vec::new());
    w.start(Vec::<String>::new()).unwrap();
    w.finish().unwrap();
    assert!(read_all(w.into_inner())[0].1.is_empty());
}

#[test]
fn index_counts_rows_and_resumes_at_sync_points() {
    let mut w = XlsxWriter::new(Vec::new());
    w.with_random_access_index(1000)
        .unwrap()
        .with_column_stats([1])
        .unwrap();
    w.start(["n", "label"]).unwrap();
    for i in 1..=25_000u32 {
        w.write_row(row![i, format!("row {i}")]).unwrap();
    }
    w.finish().unwrap();
    let mut ar = XlsxArchive::open(Cursor::new(w.into_inner())).unwrap();
    let index = ar.index().unwrap().expect("born-indexed");
    let sheet = index.sheet("xl/worksheets/sheet1.xml").unwrap();
    assert_eq!(sheet.total_rows, 25_001);
    assert_eq!(sheet.sync_points.len(), 25);
    let stats = &sheet.column_stats[0];
    assert!(stats.sorted_asc && !stats.sorted_desc);
    assert_eq!(stats.blocks.iter().map(|b| b.count).sum::<u32>(), 25_000);
    assert_eq!(
        stats.blocks.iter().map(|b| b.sum).sum::<f64>(),
        (1..=25_000u64).sum::<u64>() as f64
    );

    let p = sheet.seek_point(12_345).unwrap();
    assert_eq!(p.row, 12_002);
    let tail = ar.inflate_from(&sheet.entry, p.comp_offset).unwrap();
    assert!(tail.starts_with(b"<row r=\"12002\"><c r=\"A12002\" t=\"n\"><v>12001</v></c>"));
}

#[test]
fn numeric_strings_mode_matches_php_semantics() {
    let mut w = XlsxWriter::new(Vec::new());
    w.numeric_strings(true).unwrap();
    w.start(["v"]).unwrap();
    for v in [
        "42",
        "0123",
        "+905551112233",
        "12345678901234567",
        "1e3",
        "-.5",
        "abc",
    ] {
        w.write_row([v]).unwrap();
    }
    w.finish().unwrap();
    let col: Vec<Data> = read_all(w.into_inner())[0]
        .1
        .iter()
        .skip(1)
        .map(|r| r[0].clone())
        .collect();
    assert_eq!(
        col,
        vec![
            Data::Float(42.0),
            s("0123"),
            s("+905551112233"),
            s("12345678901234567"),
            Data::Float(1000.0),
            Data::Float(-0.5),
            s("abc")
        ]
    );
}

#[test]
fn misuse_is_reported() {
    let mut w = XlsxWriter::new(Vec::new());
    assert!(matches!(w.write_row(row![1]), Err(Error::NotStarted)));
    assert!(w.compression_level(0).is_err());
    assert!(w.set_column_format(1, "not_a_preset").is_err());
    assert!(w.set_header_style(Style::new().fill("blue")).is_err());
    w.start(["a"]).unwrap();
    assert!(matches!(w.compact(true), Err(Error::AlreadyStarted)));
    assert!(matches!(
        w.write_row(vec![Cell::Empty; 16_385]),
        Err(Error::TooManyColumns { .. })
    ));
    w.finish().unwrap();
    assert!(matches!(w.write_row(row![1]), Err(Error::Closed)));
}

#[test]
fn rolls_over_to_a_continuation_sheet_at_excels_limit() {
    if std::env::var_os("KXS_SLOW_TESTS").is_none() && cfg!(debug_assertions) {
        return; // 1M rows: run in release or with KXS_SLOW_TESTS=1
    }
    let mut w = XlsxWriter::new(std::io::sink());
    w.start(["n"]).unwrap();
    for i in 0..1_048_576u32 {
        w.write_row([i]).unwrap();
    }
    let s = w.finish().unwrap();
    assert_eq!(
        s.sheets, 2,
        "1,048,574 data rows + header fill sheet 1; the rest continue on Sheet2"
    );
}

#[cfg(feature = "stream")]
#[test]
fn byte_stream_yields_a_valid_workbook() {
    use futures_util::{StreamExt, stream};
    use kolay_xlsx_stream::stream::into_byte_stream_with_chunk_size;

    let mut w = XlsxWriter::new(Vec::new());
    w.buffer_flush_interval(100).unwrap();
    w.start(["id", "name"]).unwrap();
    let rows =
        stream::iter((1..=5_000).map(|i| Ok::<_, std::io::Error>(row![i, format!("user-{i}")])));
    let chunks: Vec<_> =
        futures_executor::block_on(into_byte_stream_with_chunk_size(w, rows, 4096).collect());
    assert!(
        chunks.len() > 1,
        "output arrives in several chunks, not at the end: {}",
        chunks.len()
    );
    let bytes: Vec<u8> = chunks
        .into_iter()
        .flat_map(|c| c.unwrap().to_vec())
        .collect();
    let rows = &read_all(bytes)[0].1;
    assert_eq!(rows.len(), 5_001);
    assert_eq!(rows[5_000], vec![Data::Float(5000.0), s("user-5000")]);

    // A failing source ends the stream with an error.
    let mut w = XlsxWriter::new(Vec::new());
    w.start(["id"]).unwrap();
    let rows = stream::iter(vec![
        Ok(row![1]),
        Err(std::io::Error::other("db went away")),
    ]);
    let out: Vec<_> =
        futures_executor::block_on(kolay_xlsx_stream::stream::into_byte_stream(w, rows).collect());
    assert!(matches!(out.last(), Some(Err(Error::Source(_)))));
}
