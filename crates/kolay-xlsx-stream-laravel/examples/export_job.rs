//! A queued export, a download route and the provider wiring.
//!
//! In a real application the rows come from a model, e.g.
//! `User::query().lazy_by_id(5000).map_ok(|u| row![u.id, u.email])`
//! (needs a `database-*` feature of `laravel-rust`).

use kolay_xlsx_stream_laravel::{Style, Xlsx, XlsxStreamServiceProvider, row};
use laravel::container::Inject;
use laravel::http::Download;
use laravel::stream::{self, StreamExt};

fn rows(
    n: u64,
) -> impl laravel::stream::Stream<Item = laravel::Result<Vec<kolay_xlsx_stream_laravel::Cell>>>
+ Send
+ 'static {
    stream::iter(1..=n).map(|i| Ok(row![i, format!("user{i}@example.com")]))
}

/// GET /users/export
pub async fn download(xlsx: Inject<Xlsx>) -> Download {
    xlsx.export(["id", "email"], rows(10_000))
        .configure(|w| {
            w.set_header_style(Style::new().bold())?;
            w.freeze_first_row()?;
            Ok(())
        })
        .download("users.xlsx")
}

#[derive(laravel::queue::Queueable)]
pub struct ExportUsers {
    pub path: String,
}

#[laravel::queue::job(queue = "exports", tries = 3)]
impl ExportUsers {
    async fn handle(self, xlsx: Inject<Xlsx>) -> laravel::Result<()> {
        xlsx.export(["id", "email"], rows(1_000_000))
            .to_disk(&self.path)
            .await
    }
}

fn main() {
    let _app = laravel::Application::configure()
        .with_providers(|p| {
            p.add(XlsxStreamServiceProvider);
        })
        .create();
    // ExportUsers { path: "exports/users.xlsx".into() }.dispatch().await?;
}
