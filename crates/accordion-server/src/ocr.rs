//! The admin's choices for reading words in scans and pictures, at
//! `/api/admin/ocr` (decision 42): on or off, and in which languages. Core
//! keeps the setting and does the work, and languages other than the ones
//! Tesseract came with download through the fetcher updates use.

use accordion_core::events::{Action, NewEvent};
use accordion_core::identity::SignedIn;
use accordion_core::texts::{self, LANGUAGES, OcrState, OcrStatus, Texts};
use accordion_module::{ApiError, Authenticated};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// Routes for admins, on the home network.
pub fn admin_routes() -> Router<AppState> {
    Router::new().route("/api/admin/ocr", get(ocr).put(set_ocr))
}

/// Where language files come from: Accordion's release, or the folder in
/// `ACCORDION_OCR_URL`, for trying them on a test machine. The second part
/// is whether it's plain HTTP. Files are checked against the hashes built
/// into this program either way.
pub fn languages_url() -> Result<(String, bool), String> {
    let Ok(url) = std::env::var("ACCORDION_OCR_URL") else {
        return Ok((texts::ocr::LANGUAGES_URL.to_owned(), false));
    };
    let url = url.trim().trim_end_matches('/');
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!(
            "ACCORDION_OCR_URL is \"{url}\". Set it to the web address of a folder of \
             language files, such as http://192.168.1.20:8000/tessdata."
        ));
    }
    Ok((url.to_owned(), url.starts_with("http://")))
}

#[derive(Serialize)]
struct LanguageView {
    /// Tesseract's code, such as `eng` or `chi_sim`. The web app names it.
    code: &'static str,
    /// How much it downloads, in bytes.
    size: u64,
}

#[derive(Serialize)]
struct OcrView {
    on: bool,
    /// The chosen languages' codes, the first tried first.
    languages: Vec<&'static str>,
    /// `off`, `preparing`, `ready`, or `failed`.
    state: &'static str,
    /// While preparing, how many bytes of how many have come.
    done: u64,
    total: u64,
    /// Why the last download failed.
    problem: Option<String>,
    /// Why this server can't read words in pictures, such as Tesseract not
    /// being installed.
    unavailable: Option<String>,
    /// Scans and pictures waiting to be read.
    waiting: u64,
    /// Every language an admin can choose.
    available: Vec<LanguageView>,
    max_languages: usize,
}

impl From<&OcrStatus> for OcrView {
    fn from(status: &OcrStatus) -> Self {
        let (state, done, total, problem) = match &status.state {
            OcrState::Off => ("off", 0, 0, None),
            OcrState::Preparing { done, total } => ("preparing", *done, *total, None),
            OcrState::Ready => ("ready", 0, 0, None),
            OcrState::Failed(problem) => ("failed", 0, 0, Some(problem.clone())),
        };
        Self {
            on: status.on,
            languages: status
                .languages
                .iter()
                .map(|language| language.code)
                .collect(),
            state,
            done,
            total,
            problem,
            unavailable: status.unavailable.clone(),
            waiting: status.waiting,
            available: LANGUAGES
                .iter()
                .map(|language| LanguageView {
                    code: language.code,
                    size: language.size,
                })
                .collect(),
            max_languages: texts::ocr::MAX_LANGUAGES,
        }
    }
}

#[derive(Deserialize)]
struct NewOcr {
    on: bool,
    languages: Vec<String>,
}

fn check_admin(me: &SignedIn) -> Result<(), ApiError> {
    if me.user.role.is_admin() {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "Only admins can change how scans and pictures are read.",
    ))
}

fn service(state: &AppState) -> Result<&Texts, ApiError> {
    state.texts.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Search isn't available on this server.",
        )
    })
}

/// `GET /api/admin/ocr`: the setting, and how it's doing.
async fn ocr(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
) -> Result<Json<OcrView>, ApiError> {
    check_admin(&me)?;
    let status = service(&state)?.ocr_status();
    Ok(Json(OcrView::from(&*status.borrow())))
}

/// `PUT /api/admin/ocr`: turns OCR on or off, in the languages given.
/// Files read in other languages are read again.
async fn set_ocr(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Json(request): Json<NewOcr>,
) -> Result<Json<OcrView>, ApiError> {
    check_admin(&me)?;
    let texts = service(&state)?;
    let before = {
        let status = texts.ocr_status();
        let status = status.borrow();
        (
            status.on,
            status
                .languages
                .iter()
                .map(|language| language.code)
                .collect::<Vec<_>>(),
        )
    };
    let languages: Vec<&str> = request.languages.iter().map(String::as_str).collect();
    texts
        .set_ocr(request.on, &languages)
        .await
        .map_err(|err| match err {
            texts::Error::UnknownLanguage(_)
            | texts::Error::NoLanguages
            | texts::Error::TooManyLanguages => {
                ApiError::new(StatusCode::BAD_REQUEST, err.to_string())
            }
            err => {
                tracing::error!(%err, "couldn't save the OCR setting");
                ApiError::server_problem()
            }
        })?;
    let status = texts.ocr_status();
    let view = OcrView::from(&*status.borrow());
    if (view.on, &view.languages) != (before.0, &before.1) {
        tracing::info!(
            user = %me.user.id,
            on = view.on,
            languages = %view.languages.join("+"),
            "changed how scans and pictures are read"
        );
        let event = NewEvent::new(Action::OcrChanged).details(serde_json::json!({
            "on": view.on,
            "languages": view.languages,
        }));
        crate::log::record(&state, &me, event).await;
    }
    Ok(Json(view))
}
