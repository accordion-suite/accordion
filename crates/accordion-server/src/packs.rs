//! Packs, files modules download once an admin turns them on, such as
//! Docs' font pack (decision 43). Core keeps them; the server downloads
//! their archives with the fetcher updates use, so requests say nothing
//! about the server.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use accordion_core::db::Database;
use accordion_core::packs::{self, Packs};

use crate::transcripts::ModelDownload;

/// Opens packs. `ACCORDION_FONTS_URL` gives a folder to download the font
/// pack's archives from in place of its release, for trying them on a test
/// machine. Archives are checked against the hashes built into this
/// program either way.
pub async fn open(db: Database, data_dir: &Path) -> Result<Packs, Box<dyn std::error::Error>> {
    let mut urls = HashMap::new();
    let mut over_http = false;
    if let Ok(url) = std::env::var("ACCORDION_FONTS_URL") {
        let url = url.trim().trim_end_matches('/');
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!(
                "ACCORDION_FONTS_URL is \"{url}\". Set it to the web address of a folder of \
                 font pack archives, such as http://192.168.1.20:8000/fonts."
            )
            .into());
        }
        over_http = url.starts_with("http://");
        urls.insert("fonts".to_owned(), url.to_owned());
    }
    let download = Arc::new(ModelDownload::new(over_http)?);
    Ok(Packs::open(db, data_dir, Some(download), urls).await?)
}

/// What a pack is, for the health and Network pages.
pub fn title(pack: &packs::Pack) -> &'static str {
    match pack.id {
        "fonts" => "Font pack",
        _ => "Downloads",
    }
}
