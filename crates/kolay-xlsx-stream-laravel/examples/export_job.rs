//! A model export as a download route and as a queued job, plus the provider wiring.
//!
//! Compiled by `cargo test` (the dev-dependency enables `database-sqlite`), so
//! the README snippets stay honest against the real framework.

use kolay_xlsx_stream_laravel::{Style, Xlsx, XlsxStreamServiceProvider, row};
use laravel::container::Inject;
use laravel::http::Download;
use laravel::model::model;
use laravel::stream::TryStreamExt;
use laravel::time::Timestamp;

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// GET /users/export
pub async fn download(xlsx: Inject<Xlsx>) -> Download {
    let rows = User::query()
        .lazy_by_id(1000)
        .map_ok(|u| row![u.id, u.name, u.email, u.created_at]);

    xlsx.export(["ID", "Name", "E-mail", "Joined"], rows)
        .configure(|w| {
            w.set_header_style(Style::new().bold().fill("#DDEBF7"))?;
            w.set_column_format(4, "datetime")?;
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
        let rows = User::query()
            .lazy_by_id(5000)
            .map_ok(|u| row![u.id, u.email]);
        xlsx.export(["id", "email"], rows).to_disk(&self.path).await
    }
}

fn main() {
    let _app = laravel::Application::configure()
        .with_providers(|p| {
            p.add(XlsxStreamServiceProvider);
        })
        .create();
    // In a handler or command: ExportUsers { path: "exports/users.xlsx".into() }.dispatch().await?;
}
