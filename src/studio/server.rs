//! The window of Aurion Studio: a page served to this computer only, at an
//! address that holds a secret (no other page or user can guess it).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::studio::job::{self, Order, Progress, Shared};
use crate::studio::nights::{self, Night};
use crate::studio::{nas, picture, volumes, Home, Settings};

const PAGE: &str = include_str!("page.html");
/// Without any page open, nor photo to clean, the program ends.
const ALONE: Duration = Duration::from_secs(180);

pub struct Studio {
    home: Home,
    settings: Mutex<Settings>,
    source: Mutex<Option<(PathBuf, Vec<Night>)>>,
    progress: Arc<Shared>,
    running: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    born: Instant,
    /// Last request, seconds after `born`.
    seen: AtomicU64,
    quit: AtomicBool,
}

type App = Arc<Studio>;
type Answer = Result<Json<Value>, Refusal>;

struct Refusal(String);

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "erreur": self.0 }))).into_response()
    }
}

impl From<String> for Refusal {
    fn from(e: String) -> Self {
        Self(e)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Disks, and even more a NAS that sleeps, answer late: never on the thread
/// that serves the page.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, Refusal> {
    tokio::task::spawn_blocking(f).await.map_err(|_| Refusal("Opération interrompue.".into()))?.map_err(Refusal)
}

impl Studio {
    pub fn new(home: Home) -> Self {
        let settings = Mutex::new(Settings::load(&home.settings));
        Self { home, settings, source: Mutex::default(), progress: Arc::default(), running: Arc::default(), stop: Arc::default(), born: Instant::now(), seen: AtomicU64::new(0), quit: AtomicBool::new(false) }
    }

    fn idle(&self) -> bool {
        if self.running.load(Ordering::Relaxed) {
            // Hours of work do not count as an absence
            self.seen.store(self.born.elapsed().as_secs(), Ordering::Relaxed);
            return false;
        }
        self.quit.load(Ordering::Relaxed) || self.born.elapsed().as_secs() > self.seen.load(Ordering::Relaxed) + ALONE.as_secs()
    }
}

pub fn router(app: App, secret: &str) -> Router {
    let at = |path: &str| format!("/{secret}{path}");
    Router::new()
        .route(&at("/"), get(page))
        .route(&at("/etat"), get(state))
        .route(&at("/lieux"), get(places))
        .route(&at("/dossiers"), get(folders))
        .route(&at("/source"), post(source))
        .route(&at("/nas"), post(set_nas))
        .route(&at("/projets"), get(projects))
        .route(&at("/reglages"), post(settings))
        .route(&at("/lancer"), post(start))
        .route(&at("/arreter"), post(stop))
        .route(&at("/apercu/:which"), get(preview))
        .route(&at("/ouvrir"), post(open_results))
        .route(&at("/quitter"), post(quit))
        .layer(axum::middleware::from_fn_with_state(app.clone(), seen))
        .with_state(app)
}

async fn seen(State(app): State<App>, request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    app.seen.store(app.born.elapsed().as_secs(), Ordering::Relaxed);
    let mut r = next.run(request).await;
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static("default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'self' blob:; frame-ancestors 'none'"));
    r
}

async fn page() -> Html<String> {
    Html(PAGE.replace("{{version}}", crate::VERSION))
}

async fn state(State(app): State<App>) -> Json<Value> {
    let p: Progress = lock(&app.progress).clone();
    let settings = lock(&app.settings).clone();
    Json(json!({ "en_cours": app.running.load(Ordering::Relaxed), "avancement": p, "apercu": p.last.as_ref().map(|(_, c)| c), "reglages": settings, "resultats": app.home.results }))
}

async fn places(State(app): State<App>) -> Answer {
    let known = lock(&app.settings).nas.clone();
    let (found, known) = blocking(move || Ok((volumes::list(), known.filter(|n| n.is_dir())))).await?;
    let settings = {
        let mut s = lock(&app.settings);
        // The share found by itself, as long as none was chosen
        if s.nas.is_none() {
            s.nas = found.iter().find(|v| v.nas).map(|v| v.path.clone());
        }
        s.clone()
    };
    let there = known.is_some() || settings.nas.as_ref().is_some_and(|n| found.iter().any(|v| v.nas && v.path == *n));
    Ok(Json(json!({ "lieux": found, "nas": settings.nas, "nas_present": there })))
}

#[derive(Deserialize)]
struct Chemin {
    chemin: PathBuf,
}

/// Folders inside a folder, to choose one.
async fn folders(Query(q): Query<Chemin>) -> Answer {
    let (dir, list) = blocking(move || {
        let list = std::fs::read_dir(&q.chemin).map_err(|e| format!("Dossier illisible : {e}"))?;
        let mut v: Vec<String> = list.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with(['.', '$'])).collect();
        v.sort_by_key(|n| n.to_lowercase());
        Ok((q.chemin, v))
    })
    .await?;
    let inside: Vec<Value> = list.iter().map(|n| json!({ "nom": n, "chemin": dir.join(n) })).collect();
    Ok(Json(json!({ "chemin": dir, "parent": dir.parent(), "dossiers": inside })))
}

/// Read the nights of a folder or of a project.
async fn source(State(app): State<App>, Json(q): Json<Chemin>) -> Answer {
    if app.running.load(Ordering::Relaxed) {
        return Err(Refusal("Un traitement est en cours.".into()));
    }
    let root = q.chemin.clone();
    let (found, in_nas) = blocking(move || Ok((nights::find(&root)?, root.join(nas::AURION).is_dir()))).await?;
    if found.iter().all(|n| n.raws.is_empty()) {
        return Err(Refusal("Aucune photo RAW d'Aurion dans ce dossier.".into()));
    }
    let list: Vec<Value> = found
        .iter()
        .filter(|n| !n.raws.is_empty())
        .map(|n| json!({ "date": n.date, "titre": nights::title(&n.date), "photos": n.raws.len(), "aurores": n.auroras(), "jpeg": n.jpegs.len() }))
        .collect();
    *lock(&app.source) = Some((q.chemin.clone(), found));
    Ok(Json(json!({ "chemin": q.chemin, "projet": in_nas, "nuits": list })))
}

async fn set_nas(State(app): State<App>, Json(q): Json<Chemin>) -> Answer {
    let path = q.chemin.clone();
    blocking(move || if volumes::is_library(&path) { Ok(()) } else { Err("Ce dossier ne contient pas d'années et de mois (par exemple 2027/03 - Mars).".into()) }).await?;
    let s = Settings { nas: Some(q.chemin), ..lock(&app.settings).clone() };
    save(&app, s)?;
    Ok(Json(json!({})))
}

fn save(app: &App, s: Settings) -> Result<(), Refusal> {
    s.check()?;
    s.save(&app.home.settings).map_err(|e| Refusal(format!("Réglages non enregistrés : {e}")))?;
    *lock(&app.settings) = s;
    Ok(())
}

async fn projects(State(app): State<App>) -> Answer {
    let Some(root) = lock(&app.settings).nas.clone() else { return Err(Refusal("NAS non choisi.".into())) };
    Ok(Json(json!({ "projets": blocking(move || nas::projects(&root)).await? })))
}

#[derive(Deserialize)]
struct Reglages {
    force: u8,
    focal_mm: f64,
}

async fn settings(State(app): State<App>, Json(q): Json<Reglages>) -> Answer {
    let s = Settings { force: q.force, focal_mm: q.focal_mm, ..lock(&app.settings).clone() };
    save(&app, s)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Destination {
    /// Kept on this computer.
    Ordinateur,
    Projet(PathBuf),
    Nouveau(String),
    /// The project the photos come from.
    SurPlace,
}

#[derive(Deserialize)]
struct Lancer {
    nuits: Vec<String>,
    aurores_seulement: bool,
    destination: Destination,
}

async fn start(State(app): State<App>, Json(q): Json<Lancer>) -> Answer {
    let (root, found) = lock(&app.source).clone().ok_or(Refusal("Choisissez d'abord les photos.".into()))?;
    let chosen: Vec<Night> = found.into_iter().filter(|n| q.nuits.contains(&n.date)).collect();
    let date = chosen.first().map(|n| n.date.clone()).ok_or(Refusal("Choisissez au moins une nuit.".into()))?;
    if !chosen.iter().any(|n| !q.aurores_seulement && !n.raws.is_empty() || n.auroras() > 0) {
        return Err(Refusal("Aucune aurore repérée par Aurion cette nuit-là. Choisissez « toutes les photos ».".into()));
    }
    let s = lock(&app.settings).clone();
    let library = s.nas.clone();
    let from_project = matches!(q.destination, Destination::SurPlace);
    let project = blocking(move || {
        let nas_dir = || library.clone().filter(|n| n.is_dir()).ok_or("Le NAS n'est pas accessible. Allumez-le, puis réessayez.".to_string());
        Ok(match q.destination {
            Destination::Ordinateur => None,
            Destination::SurPlace => Some(root).filter(|r| r.join(nas::AURION).is_dir()).ok_or("Ce dossier n'est pas un projet.".to_string()).map(Some)?,
            Destination::Nouveau(name) => Some(nas::new_project(&nas_dir()?, &date, &name)?),
            // Only a project of the list: never a folder made up elsewhere
            Destination::Projet(p) => Some(nas::projects(&nas_dir()?)?.into_iter().map(|x| x.path).find(|x| *x == p).ok_or("Projet introuvable sur le NAS.")?),
        })
    })
    .await?;
    if app.running.swap(true, Ordering::SeqCst) {
        return Err(Refusal("Un traitement est déjà en cours.".into()));
    }
    app.stop.store(false, Ordering::SeqCst);
    *lock(&app.progress) = Progress::default();
    let order = Order { nights: chosen, auroras_only: q.aurores_seulement, force: s.force, focal_mm: s.focal_mm, from_project, project, results: app.home.results.clone() };
    let (progress, stop, running) = (app.progress.clone(), app.stop.clone(), app.running.clone());
    std::thread::spawn(move || {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job::run(&order, &progress, &stop))).is_err() {
            let mut p = lock(&progress);
            p.failed.push("Arrêt imprévu du traitement. Relancez : il reprend où il en était.".into());
            p.finished = true;
        }
        running.store(false, Ordering::SeqCst);
    });
    Ok(Json(json!({})))
}

async fn stop(State(app): State<App>) -> Json<Value> {
    app.stop.store(true, Ordering::SeqCst);
    Json(json!({}))
}

async fn preview(State(app): State<App>, UrlPath(which): UrlPath<String>) -> Result<Response, Refusal> {
    let (before, after) = lock(&app.progress).last.clone().ok_or(Refusal("Pas encore de photo.".into()))?;
    let wanted = match which.as_str() {
        "avant" => before,
        "apres" => after.clone(),
        _ => return Err(Refusal("Aperçu inconnu.".into())),
    };
    let jpg = blocking(move || picture::jpeg(&wanted, &after)).await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpg).into_response())
}

async fn open_results(State(app): State<App>) -> Answer {
    let dir = app.home.results.clone();
    blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        show(dir.as_os_str()).map_err(|e| format!("Ouverture impossible : {e}"))
    })
    .await?;
    Ok(Json(json!({})))
}

async fn quit(State(app): State<App>) -> Json<Value> {
    app.quit.store(true, Ordering::Relaxed);
    Json(json!({}))
}

/// Open a folder or an address with the program the user has for it.
fn show(what: &std::ffi::OsStr) -> std::io::Result<()> {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(program).arg(what).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ())
}

/// In a window of its own when Edge, Chrome or Chromium is there, otherwise
/// in a tab of the browser.
fn show_page(url: &str) -> std::io::Result<()> {
    let app = format!("--app={url}");
    let mut browsers: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            browsers.extend(std::env::var_os(var).map(|d| Path::new(&d).join("Microsoft\\Edge\\Application\\msedge.exe")).filter(|p| p.is_file()));
        }
    } else {
        browsers.extend(["google-chrome", "chromium", "chromium-browser", "microsoft-edge"].map(PathBuf::from));
    }
    for b in browsers {
        if std::process::Command::new(b).args([app.as_str(), "--window-size=1100,860"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok() {
            return Ok(());
        }
    }
    show(url.as_ref())
}

/// 128 bits that no other program can guess.
fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Keys drawn from the system for each process
    (0..2).map(|i| { let mut h = std::hash::RandomState::new().build_hasher(); h.write_u64(i); format!("{:016x}", h.finish()) }).collect()
}

/// Serve the page until it is closed.
pub async fn run(open: bool) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let app: App = Arc::new(Studio::new(Home::of_user()));
    let secret = secret();
    let url = format!("http://{}/{secret}/", listener.local_addr()?);
    println!("Aurion Studio {} : {url}", crate::VERSION);
    if open && show_page(&url).is_err() {
        println!("Ouvrez cette adresse dans votre navigateur.");
    }
    let watched = app.clone();
    let end = async move {
        while !watched.idle() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    tokio::select! {
        r = axum::serve(listener, router(app, &secret)) => r?,
        _ = end => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum_test::TestServer;

    fn studio(t: &Path) -> (TestServer, App) {
        let app = Arc::new(Studio::new(Home { settings: t.join("config/reglages.json"), results: t.join("Images") }));
        (TestServer::new(router(app.clone(), "s3cret")).unwrap(), app)
    }

    async fn finish(s: &TestServer) -> Value {
        for _ in 0..600 {
            let v: Value = s.get("/s3cret/etat").await.json();
            if v["avancement"]["finished"] == true && v["en_cours"] == false {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never finished");
    }

    #[tokio::test]
    async fn a_whole_night_through_the_page() {
        let t = tempfile::tempdir().unwrap();
        crate::studio::nights::tests::key(&t.path().join("cle"));
        let nas = t.path().join("nas");
        std::fs::create_dir_all(nas.join("2027/03 - Mars/Norvège")).unwrap();
        let (s, _) = studio(t.path());
        assert!(s.get("/s3cret/").await.text().contains("Aurion Studio"));
        s.get("/etat").await.assert_status_not_found();
        s.get("/autre/etat").await.assert_status_not_found();

        s.post("/s3cret/nas").json(&json!({ "chemin": t.path() })).await.assert_status_bad_request();
        s.post("/s3cret/nas").json(&json!({ "chemin": nas })).await.assert_status_ok();
        let p: Value = s.get("/s3cret/projets").await.json();
        assert_eq!(p["projets"][0]["name"], "Norvège");
        let n: Value = s.post("/s3cret/source").json(&json!({ "chemin": t.path().join("cle") })).await.json();
        assert_eq!((&n["nuits"][0]["titre"], &n["nuits"][0]["aurores"]), (&json!("Nuit du 20 mars 2027"), &json!(2)));

        let launch = |d: Value| s.post("/s3cret/lancer").json(&json!({ "nuits": ["2027-03-20"], "aurores_seulement": true, "destination": d }));
        launch(json!({ "projet": t.path() })).await.assert_status_bad_request();
        launch(json!({ "nouveau": "../dehors" })).await.assert_status_bad_request();
        launch(json!("sur_place")).await.assert_status_bad_request();
        launch(json!({ "nouveau": "Nuit du 20 mars 2027" })).await.assert_status_ok();
        let v = finish(&s).await;
        assert_eq!((&v["avancement"]["sent"], &v["avancement"]["failed"]), (&json!(2), &json!([])));
        let project = nas.join("2027/03 - Mars/Nuit du 20 mars 2027");
        assert!(project.join("01_Aurion/Originaux Aurion").is_dir());
        for w in ["avant", "apres"] {
            assert_eq!(s.get(&format!("/s3cret/apercu/{w}")).await.header("content-type"), "image/jpeg");
        }
        // The same project, as photos sent from the iPad would be
        let n: Value = s.post("/s3cret/source").json(&json!({ "chemin": project })).await.json();
        assert_eq!(n["projet"], true);
        launch(json!("sur_place")).await.assert_status_ok();
        assert_eq!(finish(&s).await["avancement"]["already"], 2);
    }

    #[tokio::test]
    async fn settings_are_kept_and_checked() {
        let t = tempfile::tempdir().unwrap();
        let (s, app) = studio(t.path());
        s.post("/s3cret/reglages").json(&json!({ "force": 60, "focal_mm": 7.5 })).await.assert_status_ok();
        s.post("/s3cret/reglages").json(&json!({ "force": 101, "focal_mm": 7.5 })).await.assert_status_bad_request();
        s.post("/s3cret/reglages").json(&json!({ "force": 60, "focal_mm": 0 })).await.assert_status_bad_request();
        assert_eq!(Settings::load(&app.home.settings), Settings { nas: None, force: 60, focal_mm: 7.5 });
        assert!(!app.idle());
        s.post("/s3cret/quitter").await.assert_status_ok();
        assert!(app.idle());
        assert!(secret() != secret() && secret().len() == 32);
    }
}
