//! KXSI conformance (SPEC.md §8): the PHP reference implementation's
//! vectors, read by this crate.
//!
//! * Reader side: decode every `<name>.sidecar.hex`, reproduce the core,
//!   `SCRC` and `STAT` parts of `<name>.expected.json` exactly, verify the
//!   `SCRC` semantics by inflating the sheet, and resume inflation at every
//!   sync point with a fresh decoder.
//! * Writer side: issue the calls `tests/SpecVectors/generate.php` makes and
//!   require the same bytes — sidecar, every sheet stream (compressed), and
//!   every static part.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use kolay_xlsx_stream::archive::XlsxArchive;
use kolay_xlsx_stream::index::{ENTRY_PATH, Index};
use kolay_xlsx_stream::{Cell, XlsxWriter, row};
use serde_json::Value;

const VECTORS: &[&str] = &[
    "vector-01-plain-indexed",
    "vector-02-stats",
    "vector-03-multisheet",
    "vector-04-sorted",
    "vector-05-sketches",
    "vector-06-string-zones",
    "vector-07-range-quantiles",
    "vector-08-top-values",
    "vector-09-arg-pointers",
    "vector-10-correlations",
];

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn sidecar(name: &str) -> Vec<u8> {
    let hex: String = fs::read_to_string(fixture(&format!("{name}.sidecar.hex")))
        .unwrap()
        .split_whitespace()
        .collect();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn expected(name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(fixture(&format!("{name}.expected.json"))).unwrap())
        .unwrap()
}

#[test]
fn reader_reproduces_every_golden() {
    for name in VECTORS {
        let payload = sidecar(name);
        let index = Index::decode(&payload).unwrap_or_else(|e| panic!("{name}: {e}"));
        let golden = expected(name);

        assert_eq!(
            index.sync_period as u64,
            golden["sync_period"].as_u64().unwrap(),
            "{name}"
        );
        let sheets = golden["sheets"].as_array().unwrap();
        assert_eq!(index.sheets.len(), sheets.len(), "{name}");

        for (s, g) in index.sheets.iter().zip(sheets) {
            assert_eq!(s.entry, g["entry"].as_str().unwrap(), "{name}");
            assert_eq!(
                s.total_rows as u64,
                g["total_rows"].as_u64().unwrap(),
                "{name}"
            );
            assert_eq!(
                s.sheet_crc32 as u64,
                g["sheet_crc32"].as_u64().unwrap(),
                "{name}"
            );

            let points: Vec<(u64, u64, u64)> = g["sync_points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    (
                        p["row"].as_u64().unwrap(),
                        p["comp_offset"].as_u64().unwrap(),
                        p["uncomp_offset"].as_u64().unwrap(),
                    )
                })
                .collect();
            let ours: Vec<(u64, u64, u64)> = s
                .sync_points
                .iter()
                .map(|p| (p.row, p.comp_offset, p.uncomp_offset))
                .collect();
            assert_eq!(ours, points, "{name}: sync points");

            let crcs: Vec<u32> = g["sync_point_crcs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u32)
                .collect();
            assert_eq!(
                s.sync_point_crcs.as_deref(),
                Some(&crcs[..]),
                "{name}: SCRC"
            );

            let stats = g["column_stats"].as_object().unwrap();
            assert_eq!(s.column_stats.len(), stats.len(), "{name}: STAT columns");
            for c in &s.column_stats {
                let gc = &stats[&c.column.to_string()];
                assert_eq!(c.sorted_asc, gc["sorted_asc"].as_bool().unwrap(), "{name}");
                assert_eq!(
                    c.sorted_desc,
                    gc["sorted_desc"].as_bool().unwrap(),
                    "{name}"
                );
                let blocks = gc["blocks"].as_array().unwrap();
                assert_eq!(c.blocks.len(), blocks.len(), "{name}");
                for (b, gb) in c.blocks.iter().zip(blocks) {
                    assert_eq!(b.min, gb["min"].as_f64().unwrap(), "{name}");
                    assert_eq!(b.max, gb["max"].as_f64().unwrap(), "{name}");
                    assert_eq!(b.sum, gb["sum"].as_f64().unwrap(), "{name}");
                    assert_eq!(b.count as u64, gb["count"].as_u64().unwrap(), "{name}");
                    assert_eq!(b.other as u64, gb["other"].as_u64().unwrap(), "{name}");
                }
            }
        }

        // Sections this crate does not implement yet are skipped, never fatal;
        // when there are none, re-encoding reproduces the exact bytes.
        if index.unknown_sections.is_empty() {
            assert_eq!(index.encode(), payload, "{name}: re-encode");
        }
    }
}

#[test]
fn sidecar_in_archive_matches_hexdump_and_container() {
    for name in VECTORS {
        let mut ar =
            XlsxArchive::open(fs::File::open(fixture(&format!("{name}.xlsx"))).unwrap()).unwrap();
        assert_eq!(ar.read_entry(ENTRY_PATH).unwrap(), sidecar(name), "{name}");
        let index = ar
            .index()
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: index reported stale"));

        for s in &index.sheets {
            let sheet = ar.read_entry(&s.entry).unwrap();
            for (k, p) in s.sync_points.iter().enumerate() {
                // SCRC semantics: CRC of the uncompressed prefix before the sync point.
                let crc = crc32fast::hash(&sheet[..p.uncomp_offset as usize]);
                assert_eq!(
                    Some(crc),
                    s.sync_point_crcs.as_ref().map(|c| c[k]),
                    "{name}"
                );
                // Resume at the sync point with a fresh inflater: whole rows, starting at `row`.
                let tail = ar.inflate_from(&s.entry, p.comp_offset).unwrap();
                assert_eq!(&tail[..], &sheet[p.uncomp_offset as usize..], "{name}");
                let head = String::from_utf8_lossy(&tail[..tail.len().min(32)]);
                if p.row <= s.total_rows as u64 {
                    assert!(
                        head.starts_with(&format!("<row r=\"{}\"", p.row)),
                        "{name}: {head}"
                    );
                } else {
                    assert!(head.starts_with("</sheetData>"), "{name}: {head}");
                }
            }
        }
    }
}

#[test]
fn corrupted_sidecars_are_rejected() {
    let good = sidecar("vector-02-stats");
    // Flip a payload byte: CRC must catch it.
    let mut bad = good.clone();
    bad[20] ^= 0xFF;
    assert!(Index::decode(&bad).is_err());
    // Unknown must-understand flag.
    let mut flagged = good.clone();
    flagged[5] = 1;
    assert!(Index::decode(&flagged).is_err());
    // Wrong version.
    let mut v3 = good.clone();
    v3[4] = 3;
    assert!(Index::decode(&v3).is_err());
    // Truncation.
    assert!(Index::decode(&good[..good.len() - 3]).is_err());
    assert!(Index::decode(b"KXSI").is_err());
}

#[test]
fn hostile_archives_error_instead_of_panicking() {
    for junk in [&b""[..], b"PK", b"PK\x05\x06", &[0u8; 21][..]] {
        assert!(XlsxArchive::open(Cursor::new(junk.to_vec())).is_err());
    }
    let good = fs::read(fixture("vector-01-plain-indexed.xlsx")).unwrap();
    let ar = XlsxArchive::open(Cursor::new(good.clone())).unwrap();
    let sheet = ar.entry("xl/worksheets/sheet1.xml").unwrap().clone();

    // Locate this entry's central-directory record and lie about its sizes.
    let name = b"xl/worksheets/sheet1.xml";
    let cd = (0..good.len() - 4)
        .rev()
        .find(|&i| good[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] && good[i + 46..].starts_with(name))
        .unwrap();

    let mut huge = good.clone();
    huge[cd + 20..cd + 24].copy_from_slice(&u32::MAX.to_le_bytes()); // compressed size
    assert!(
        XlsxArchive::open(Cursor::new(huge)).is_err(),
        "entry past EOF is rejected at open"
    );

    let mut bomb = good.clone();
    bomb[cd + 24..cd + 28].copy_from_slice(&16u32.to_le_bytes()); // uncompressed size
    let mut ar = XlsxArchive::open(Cursor::new(bomb)).unwrap();
    assert!(
        ar.read_entry("xl/worksheets/sheet1.xml").is_err(),
        "inflation is capped at the declared size"
    );
    assert!(
        ar.inflate_from("xl/worksheets/sheet1.xml", 0)
            .unwrap()
            .len()
            <= 16
    );
    assert!(sheet.uncompressed_size > 16);
}

// ─── writer parity ────────────────────────────────────────────────────────

fn assert_same_archive(name: &str, ours: Vec<u8>) {
    let mut php =
        XlsxArchive::open(fs::File::open(fixture(&format!("{name}.xlsx"))).unwrap()).unwrap();
    let mut rust = XlsxArchive::open(Cursor::new(ours)).unwrap();
    let php_names: Vec<String> = php.entries().iter().map(|e| e.name.clone()).collect();
    let rust_names: Vec<String> = rust.entries().iter().map(|e| e.name.clone()).collect();
    assert_eq!(rust_names, php_names, "{name}: entry order");
    // Compressed bytes (and so the sidecar's comp_offsets) are pinned only with
    // the zlib backend — the PHP package uses zlib. The pure-Rust backend must
    // still produce the same XML and the same index apart from comp_offset.
    let zlib = cfg!(feature = "zlib");
    for entry in php_names {
        let (ru, pu) = (
            rust.read_entry(&entry).unwrap(),
            php.read_entry(&entry).unwrap(),
        );
        if entry == ENTRY_PATH && !zlib {
            let strip = |b: &[u8]| {
                let mut i = Index::decode(b).unwrap();
                i.sheets
                    .iter_mut()
                    .flat_map(|s| s.sync_points.iter_mut())
                    .for_each(|p| p.comp_offset = 0);
                i
            };
            assert_eq!(
                strip(&ru),
                strip(&pu),
                "{name}: index apart from comp_offset"
            );
            continue;
        }
        assert_eq!(
            String::from_utf8_lossy(&ru),
            String::from_utf8_lossy(&pu),
            "{name}: {entry} (uncompressed)"
        );
        let (r, p) = (
            rust.entry(&entry).unwrap().clone(),
            php.entry(&entry).unwrap().clone(),
        );
        assert_eq!(
            (r.crc32, r.uncompressed_size),
            (p.crc32, p.uncompressed_size),
            "{name}: {entry}"
        );
        if zlib {
            assert!(
                rust.read_raw(&entry).unwrap() == php.read_raw(&entry).unwrap(),
                "{name}: {entry} (compressed bytes)"
            );
            assert_eq!(
                (r.compressed_size, r.local_header_offset),
                (p.compressed_size, p.local_header_offset),
                "{name}: {entry}"
            );
        }
    }
}

fn writer() -> XlsxWriter<Vec<u8>> {
    XlsxWriter::new(Vec::new())
}

#[test]
fn writer_reproduces_vector_01() {
    let mut w = writer();
    w.with_random_access_index(100)
        .unwrap()
        .buffer_flush_interval(100)
        .unwrap();
    w.start(["id", "name"]).unwrap();
    for i in 1..=250 {
        w.write_row(row![i, format!("user-{i}")]).unwrap();
    }
    w.finish().unwrap();
    assert_same_archive("vector-01-plain-indexed", w.into_inner());
}

#[test]
fn writer_reproduces_vector_02() {
    let mut w = writer();
    w.with_random_access_index(100)
        .unwrap()
        .with_column_stats([2])
        .unwrap()
        .buffer_flush_interval(100)
        .unwrap();
    w.start(["id", "amount", "label"]).unwrap();
    for i in 1..=300 {
        let amount: Cell = if i % 10 == 0 {
            "n/a".into()
        } else {
            (((i * 7) % 100) as f64 + 0.5).into()
        };
        w.write_row(row![i, amount, format!("row-{i}")]).unwrap();
    }
    w.finish().unwrap();
    assert_same_archive("vector-02-stats", w.into_inner());
}

#[test]
fn writer_reproduces_vector_03() {
    let mut w = writer();
    w.with_random_access_index(50)
        .unwrap()
        .with_column_stats([1])
        .unwrap()
        .buffer_flush_interval(50)
        .unwrap();
    w.start(["id", "name"]).unwrap();
    for i in 1..=100 {
        w.write_row(row![i, format!("alpha-{i}")]).unwrap();
    }
    w.new_sheet("Second", Some(["id", "name"])).unwrap();
    for i in 1..=200 {
        w.write_row(row![i * 3, format!("beta-{i}")]).unwrap();
    }
    w.finish().unwrap();
    assert_same_archive("vector-03-multisheet", w.into_inner());
}

#[test]
fn writer_reproduces_vector_04() {
    let mut w = writer();
    w.with_random_access_index(100)
        .unwrap()
        .with_column_stats([1, 2, 3])
        .unwrap()
        .buffer_flush_interval(100)
        .unwrap();
    w.start(["asc", "desc", "shuffled"]).unwrap();
    for i in 1..=300 {
        w.write_row(row![i, 1000 - i, (i * 37) % 100]).unwrap();
    }
    w.finish().unwrap();
    assert_same_archive("vector-04-sorted", w.into_inner());
}

// ─── feature parity (fixtures from tools/crosscheck/fixtures.php) ─────────

fn features(compact: bool) -> Vec<u8> {
    use kolay_xlsx_stream::{ExcelDateTime, Style};
    let mut w = writer();
    w.compact(compact).unwrap();
    w.numeric_strings(true).unwrap(); // the PHP writer sniffs numeric strings
    w.with_random_access_index(100)
        .unwrap()
        .with_column_stats([1, 3, 7])
        .unwrap();
    w.buffer_flush_interval(50).unwrap();
    w.set_header_style(Style::new().bold().color("#FFFFFF").fill("#4F81BD"))
        .unwrap();
    let hl = w
        .register_row_style(Style::new().fill("#FFF2CC").bold())
        .unwrap();
    w.set_column_format(3, "currency_try").unwrap();
    w.set_column_format(4, "datetime").unwrap();
    w.set_column_builtin_format(5, 10).unwrap();
    w.freeze_panes(1, 1).unwrap().auto_filter(true).unwrap();
    w.set_column_widths([(2, 28.5)])
        .unwrap()
        .auto_column_width(true)
        .unwrap();
    w.start([
        "id", "name", "salary", "start", "ratio", "active", "code", "note",
    ])
    .unwrap();
    for i in 1..=300i64 {
        let r = row![
            i,
            format!("Çalışan #{i} & <co> \"q\""),
            if i % 7 == 0 {
                Cell::from("n/a")
            } else {
                Cell::from(i as f64 * 1234.5)
            },
            ExcelDateTime::from_unix(1_705_314_645 + i * 3700),
            i as f64 / 8.0,
            i % 2 == 0,
            if i % 5 == 0 {
                format!("00{i}")
            } else {
                (i * 3).to_string()
            },
            if i % 11 == 0 {
                Cell::Empty
            } else if i % 13 == 0 {
                Cell::from("")
            } else {
                Cell::from(" padded ")
            }
        ];
        if i % 10 == 0 {
            w.write_styled_row(r, hl).unwrap()
        } else {
            w.write_row(r).unwrap()
        }
    }
    w.clear_column_formats().unwrap();
    w.new_sheet("Ek: Sayfa/2", Some(["k", "v"])).unwrap();
    for i in 1..=120 {
        w.write_row(row![format!("x{i}"), i as f64 * 0.25]).unwrap();
    }
    w.finish().unwrap();
    w.into_inner()
}

#[test]
fn writer_matches_php_on_styles_formats_layout_and_dates() {
    assert_same_archive("php-features-classic", features(false));
}

#[test]
fn writer_matches_php_in_compact_mode() {
    assert_same_archive("php-features-compact", features(true));
}
