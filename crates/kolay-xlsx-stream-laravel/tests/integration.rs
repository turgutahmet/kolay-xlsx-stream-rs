//! Exports through the real framework: provider, config, disks and downloads.

use std::io::Cursor;

use futures_util::{StreamExt, TryStreamExt, stream};
use kolay_xlsx_stream::archive::XlsxArchive;
use kolay_xlsx_stream_laravel::{Style, Xlsx, XlsxStreamConfig, XlsxStreamServiceProvider, row};
use laravel::config::Env;
use laravel::http::IntoResponse;

fn application() -> laravel::Application {
    laravel::Application::configure()
        .replace_env(Env::default())
        .with_providers(|p| {
            p.add(XlsxStreamServiceProvider);
        })
        .create()
}

fn users(
    n: u32,
) -> impl futures_util::Stream<Item = laravel::Result<Vec<kolay_xlsx_stream::Cell>>> + Send + 'static
{
    stream::iter((1..=n).map(|i| Ok(row![i, format!("user-{i}"), i as f64 * 1.5])))
}

async fn read_disk(disk: &laravel::storage::Disk, path: &str) -> Vec<u8> {
    let file = disk.read_stream(path).await.unwrap();
    file.stream
        .map_ok(|b| b.to_vec())
        .try_concat()
        .await
        .unwrap()
}

fn sheet_rows(bytes: Vec<u8>) -> (u32, String) {
    let mut ar = XlsxArchive::open(Cursor::new(bytes)).unwrap();
    let sheet = String::from_utf8(ar.read_entry("xl/worksheets/sheet1.xml").unwrap()).unwrap();
    (sheet.matches("<row").count() as u32, sheet)
}

#[laravel::test(app = crate::application)]
async fn provider_registers_service_with_env_defaults(_app: laravel::Application) {
    let xlsx = laravel::resolve::<Xlsx>().await.unwrap();
    assert_eq!(xlsx.config().compression_level, 5);
    assert_eq!(xlsx.config().buffer_flush_interval, 1000);
    assert_eq!(xlsx.config().index_every, 0);
    assert_eq!(xlsx.config().disk, None);
}

#[laravel::test(app = crate::application)]
async fn exports_to_a_disk(_app: laravel::Application) {
    let disk = laravel::storage::fake("local").unwrap();
    let xlsx = laravel::resolve::<Xlsx>().await.unwrap();
    xlsx.export(["id", "name", "score"], users(10_000))
        .configure(|w| {
            w.set_header_style(Style::new().bold())?;
            w.set_column_format(3, "decimal")?;
            w.with_random_access_index(1000)?;
            Ok(())
        })
        .to_disk("exports/users.xlsx")
        .await
        .unwrap();

    let bytes = read_disk(
        &laravel::storage::disk("local").unwrap(),
        "exports/users.xlsx",
    )
    .await;
    let mut ar = XlsxArchive::open(Cursor::new(bytes.clone())).unwrap();
    let index = ar.index().unwrap().expect("born-indexed");
    assert_eq!(index.sheets[0].total_rows, 10_001);
    let (rows, sheet) = sheet_rows(bytes);
    assert_eq!(rows, 10_001);
    assert!(sheet.contains("<t>user-10000</t>"));
    drop(disk);
}

#[laravel::test(app = crate::application)]
async fn download_streams_an_attachment(_app: laravel::Application) {
    let xlsx = laravel::resolve::<Xlsx>().await.unwrap();
    let response = xlsx
        .export(["id", "name", "score"], users(500))
        .download("users.xlsx")
        .into_response();
    assert_eq!(
        response.headers()["content-type"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    assert!(
        response.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains("users.xlsx")
    );
    let body = laravel::axum::body::to_bytes(response.into_http().into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(sheet_rows(body.to_vec()).0, 501);
}

#[laravel::test(app = crate::application)]
async fn source_errors_fail_the_write(_app: laravel::Application) {
    let _disk = laravel::storage::fake("local").unwrap();
    let xlsx = laravel::resolve::<Xlsx>().await.unwrap();
    let rows = stream::iter(vec![Ok(row![1]), Err(laravel::Error::msg("cursor lost"))]);
    let err = xlsx
        .export(["id"], rows)
        .to_disk("exports/broken.xlsx")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("cursor lost"), "{err}");
}

#[tokio::test]
async fn works_without_the_container() {
    let xlsx = Xlsx::new(XlsxStreamConfig::from_env(&Env::default()));
    let chunks: Vec<_> = xlsx
        .export(
            ["n"],
            stream::iter((0..100).map(|i| Ok::<_, std::io::Error>([i]))),
        )
        .into_stream()
        .collect()
        .await;
    let bytes: Vec<u8> = chunks
        .into_iter()
        .flat_map(|c| c.unwrap().to_vec())
        .collect();
    assert_eq!(sheet_rows(bytes).0, 101);
}

fn s3_application() -> laravel::Application {
    laravel::Application::configure()
        .replace_env(Env::from_process())
        .with_providers(|p| {
            p.add(XlsxStreamServiceProvider);
        })
        .create()
}

/// Real S3 round trip. Runs only when `KXS_S3_TEST=1` and the usual
/// `AWS_*` variables (`AWS_BUCKET`, `AWS_DEFAULT_REGION`, credentials) are set.
#[laravel::test(app = crate::s3_application)]
async fn s3_multipart_round_trip(_app: laravel::Application) {
    if std::env::var("KXS_S3_TEST").as_deref() != Ok("1") {
        eprintln!("skipped: set KXS_S3_TEST=1 and AWS_* to run");
        return;
    }
    let disk = laravel::storage::disk("s3").unwrap();
    // KXS_S3_KEEP_KEY keeps the upload (for reading it from PHP); otherwise a temp key is deleted.
    let keep = std::env::var("KXS_S3_KEEP_KEY").ok();
    let path = keep
        .clone()
        .unwrap_or_else(|| format!("kolay-xlsx-stream-rs-test/{}.xlsx", std::process::id()));
    let xlsx = laravel::resolve::<Xlsx>().await.unwrap();
    let started = std::time::Instant::now();
    // 600k rows ≈ 12 MB compressed: more than one 8 MiB multipart part.
    xlsx.export(["id", "name", "score"], users(600_000))
        .configure(|w| w.with_random_access_index(10_000).map(|_| ()))
        .to(&disk, &path)
        .await
        .unwrap();
    let uploaded = started.elapsed();
    let bytes = read_disk(&disk, &path).await;
    eprintln!("s3: {} bytes uploaded in {uploaded:?}", bytes.len());
    let mut ar = XlsxArchive::open(Cursor::new(bytes)).unwrap();
    assert_eq!(ar.index().unwrap().unwrap().sheets[0].total_rows, 600_001);
    if keep.is_none() {
        disk.delete(&path).await.unwrap();
    }

    // KXS_S3_PHP_KEY: a workbook the PHP package wrote to S3 (tools/crosscheck).
    if let Ok(php_key) = std::env::var("KXS_S3_PHP_KEY") {
        let bytes = read_disk(&disk, &php_key).await;
        let mut ar = XlsxArchive::open(Cursor::new(bytes)).unwrap();
        let index = ar.index().unwrap().expect("PHP wrote a born-indexed file");
        assert_eq!(index.sheets[0].total_rows, 50_001);
        let p = index.sheets[0].seek_point(25_001).unwrap();
        let tail = String::from_utf8(
            ar.inflate_from(&index.sheets[0].entry, p.comp_offset)
                .unwrap(),
        )
        .unwrap();
        assert!(tail.contains("<row r=\"25001\"><c r=\"A25001\" t=\"n\"><v>25000</v></c><c r=\"B25001\" t=\"inlineStr\"><is><t>user-25000</t>"));
        eprintln!(
            "rust read PHP's S3 workbook: {} rows, resumed at sync row {}",
            index.sheets[0].total_rows, p.row
        );
    }
}
