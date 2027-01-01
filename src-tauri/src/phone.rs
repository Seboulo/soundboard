//! Contrôle depuis un téléphone : une petite page web servie sur le réseau
//! local. L'adresse contient un code secret (`t=`) sans lequel rien ne
//! répond, pour que les autres appareils du réseau ne puissent pas jouer de
//! sons.

use serde_json::Value;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tiny_http::{Header, Method, Response, Server};

const PAGE: &str = include_str!("../../ui/phone.html");
const EMOJI: &str = include_str!("../../ui/emoji.js");
/// Balise de la page remplacée par le script lui-même : tout tient en une
/// demande, avec le code secret.
const EMOJI_TAG: &str = r#"<script src="emoji.js"></script>"#;
/// Icône de la page posée sur l'écran d'accueil du téléphone.
const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");
/// La même écriture que la fenêtre du PC.
const FONT: &[u8] = include_bytes!("../../ui/fonts/SchibstedGrotesk-latin.woff2");

/// Ce que la page du téléphone demande à l'app.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// Sons, onglets et sons en cours.
    State,
    /// Icône et manifeste, pour « Ajouter à l'écran d'accueil ».
    Icon,
    Manifest,
    /// Police de la page.
    Font,
    Play(String),
    /// Le fichier d'un son, pour le jouer sur le téléphone lui-même.
    Sound(String),
    /// L'image fixe d'un son.
    Image(String),
    Stop,
    Random(Option<String>),
    /// Salon : jouer chez ce pote (None : chez moi).
    Target(Option<String>),
    /// Extraits : chercher des GIF.
    Gifs(String),
    /// Extraits : chercher des vidéos YouTube (mots-clés, n° du premier résultat).
    Videos(String, u32),
    /// Extraits : préparer un GIF, une vidéo par lien, ou un fichier envoyé.
    ClipGif(String),
    /// Vidéo d'un lien, et où commencer si elle est trop longue pour être prise entière.
    ClipLink(String, Option<f64>),
    /// La vidéo préparée (ou sa piste audio à part), pour choisir le passage sur le téléphone.
    ClipMedia(String, bool),
    ClipUpload { ext: String, file: PathBuf },
    /// Extraits : envoyer ce qui a été préparé.
    ClipSend { media: String, title: String, to: Option<String>, start: Option<f64>, end: Option<f64>, sound: Option<String> },
    /// Un extrait gardé ou de l'historique, en vidéo, et son image.
    Clip(String),
    ClipImage(String),
    /// Le renvoyer à un pote (None : à tout le salon).
    ClipResend { id: String, title: String, to: Option<String> },
    /// Son ajouté dans l'appli du téléphone : son fichier, son numéro là-bas
    /// (`uid`, un envoi répété ne le double pas) et ses réglages.
    SoundAdd { uid: String, ext: String, name: String, emoji: Option<String>, category: Option<String>, file: PathBuf },
    /// Lien collé ou partagé sur le téléphone dont seul le PC sait tirer le
    /// son (YouTube, TikTok, Instagram, X).
    SoundLink { uid: String, url: String, name: Option<String>, category: Option<String> },
    /// Nom, emoji et onglet changés sur le téléphone (absent : inchangé, vide : enlevé).
    /// `set` : découpe, volume et effets choisis dans l'éditeur du téléphone.
    SoundEdit { id: String, name: Option<String>, emoji: Option<String>, category: Option<String>, set: Option<SoundSet> },
    /// Éditeur : la forme du son et ses réglages actuels.
    SoundInfo(String),
    /// Éditeur : écouter sur le téléphone des réglages pas encore enregistrés.
    SoundPreview(String, SoundSet),
    /// Son retiré sur le téléphone juste après l'avoir ajouté.
    SoundRemove(String),
    /// La clé Freesound, pour que l'appli cherche aussi sans le PC.
    FreesoundKey,
}

/// Réglages de l'éditeur de sons du téléphone.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct SoundSet {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    #[serde(default)]
    pub cuts: Vec<crate::cuts::Cut>,
    pub volume: f32,
    #[serde(default)]
    pub fx: crate::sound_fx::SoundFx,
}

/// Son ajouté depuis le téléphone : l'appli en refuse déjà au-delà de 50 Mo.
const MAX_SOUND_UPLOAD: u64 = 60 * 1024 * 1024;

/// Photo ou vidéo envoyée depuis le téléphone (allégée ensuite, voir
/// `clip::from_upload`) : une minute filmée en pèse souvent une centaine de Mo.
const MAX_UPLOAD: u64 = 250 * 1024 * 1024;

/// Demandes traitées en même temps, au plus (un navigateur en ouvre 6).
const MAX_ACTIVE: usize = 32;

/// Le PC est sur un réseau que Windows dit « public » (Wi-Fi de gare,
/// d'hôtel…) : n'importe qui dessus pourrait lire le code (pas de HTTPS sur
/// un réseau local), et le pare-feu de Windows y bloque souvent le téléphone.
pub fn on_public_network() -> bool {
    #[cfg(windows)]
    {
        public_network()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn public_network() -> bool {
    use windows::Win32::Networking::NetworkListManager::{
        INetworkListManager, NetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_PUBLIC,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    // Dans son propre fil : COM y est initialisé comme il faut, puis libéré.
    thread::spawn(|| {
        // SAFETY: COM initialisé et libéré sur ce fil ; les objets sont
        // relâchés avant `CoUninitialize` (fin de la fermeture).
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let public = (|| -> windows::core::Result<bool> {
                let nlm: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
                let networks = nlm.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
                loop {
                    let mut item = [None];
                    let mut fetched = 0u32;
                    networks.Next(&mut item, Some(&mut fetched))?;
                    let Some(network) = item[0].take().filter(|_| fetched == 1) else { return Ok(false) };
                    if network.GetCategory()? == NLM_NETWORK_CATEGORY_PUBLIC {
                        return Ok(true);
                    }
                }
            })()
            .unwrap_or(false);
            if init {
                CoUninitialize();
            }
            public
        }
    })
    .join()
    .unwrap_or(false)
}

/// Ce que l'app répond.
pub enum Reply {
    Json(Value),
    /// Fichier du PC (son, image ou vidéo), envoyé tel quel.
    File(std::fs::File),
    /// Son recalculé (découpe, effets), en WAV.
    Wav(Vec<u8>),
}

/// Fichiers en cours de réception.
fn uploads() -> PathBuf {
    std::env::temp_dir().join("soundboard-telephone")
}

pub type Handler = Arc<dyn Fn(Request) -> Result<Reply, String> + Send + Sync>;

pub struct PhoneServer {
    server: Option<Arc<Server>>,
    port: u16,
    thread: Option<JoinHandle<()>>,
}

impl PhoneServer {
    pub fn start(port: u16, token: String, handler: Handler) -> Result<Self, String> {
        let server = Arc::new(
            Server::http(("0.0.0.0", port))
                .map_err(|e| format!("le port {port} est déjà pris par un autre programme ({e})"))?,
        );
        let port = server.server_addr().to_ip().map_or(port, |a| a.port());
        // Restes d'envois interrompus, jusqu'à 250 Mo chacun. Une seule fois :
        // changer un réglage relance le serveur, peut-être en plein envoi.
        static CLEAN: std::sync::Once = std::sync::Once::new();
        CLEAN.call_once(|| drop(std::fs::remove_dir_all(uploads())));
        let srv = server.clone();
        let thread = thread::Builder::new()
            .name("phone".into())
            .spawn(move || {
                // Une requête par fil : récupérer une vidéo (jusqu'à une minute)
                // ne doit pas bloquer « Tout arrêter » ni les sons.
                // Au plus `MAX_ACTIVE` à la fois : quelqu'un d'autre sur le
                // réseau ne peut pas ouvrir des fils sans fin, même sans le code.
                let active = Arc::new(AtomicUsize::new(0));
                for request in srv.incoming_requests() {
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_ACTIVE {
                        active.fetch_sub(1, Ordering::AcqRel);
                        let _ = request.respond(Response::from_string("occupé").with_status_code(503));
                        continue;
                    }
                    // Place rendue quoi qu'il arrive, même si la réponse plante :
                    // sinon, au bout de 32 plantages, le téléphone n'a plus rien.
                    let place = Place(active.clone());
                    let (token, handler) = (token.clone(), handler.clone());
                    let _ = thread::Builder::new().name("phone-req".into()).spawn(move || {
                        let _place = place;
                        respond(request, &token, &handler);
                    });
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            server: Some(server),
            port,
            thread: Some(thread),
        })
    }
}

/// Une demande en cours ; sa place se libère toute seule à la fin.
struct Place(Arc<AtomicUsize>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Drop for PhoneServer {
    fn drop(&mut self) {
        let Some(server) = self.server.take() else { return };
        server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        drop(server);
        // tiny_http ne libère le port qu'à la connexion suivante, et la sienne
        // vise 0.0.0.0, que Windows refuse : on en fait une, puis on attend que
        // le port soit libre. Sinon le serveur suivant en prend un autre, et le
        // téléphone ne trouve plus le PC.
        for _ in 0..40 {
            let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
            if TcpListener::bind(("0.0.0.0", self.port)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("en-tête valide")
}

fn send(request: tiny_http::Request, status: u16, content_type: &str, body: String) {
    let response = Response::from_string(body)
        .with_status_code(status)
        .with_header(header("Content-Type", content_type))
        .with_header(header("Cache-Control", "no-store"));
    let _ = request.respond(response);
}

/// Sépare le chemin et les paramètres d'une adresse (`/api/play?t=…&id=…`).
pub fn parse_url(url: &str) -> (&str, Vec<(&str, &str)>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let params = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .collect();
    (path, params)
}

fn param<'a>(params: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Identifiant demandé (son ou vidéo), s'il a une forme valable.
fn item_id(params: &[(&str, &str)]) -> Option<String> {
    param(params, "id")
        .filter(|id| id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_string)
}

/// Compare sans s'arrêter au premier caractère différent.
/// Formats que le PC sait lire (comme `AUDIO_EXTENSIONS` dans lib.rs).
const SOUND_EXTENSIONS: &[&str] = &["mp3", "wav", "ogg", "flac", "m4a", "aac"];

/// Numéro donné par l'appli à un son : lettres, chiffres et tirets seulement.
fn phone_uid(uid: Option<String>) -> Option<String> {
    uid.filter(|u| (8..=64).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Décide quoi faire d'une requête ; `None` si la route n'existe pas.
pub fn route(method: &Method, url: &str, token: &str) -> Result<Option<Option<Request>>, ()> {
    let (path, params) = parse_url(url);
    if token.is_empty() || !param(&params, "t").is_some_and(|t| same_token(t, token)) {
        return Err(());
    }
    let action = match (method, path) {
        (Method::Get, "/") => Some(None),
        (Method::Get, "/api/state") => Some(Some(Request::State)),
        (Method::Get, "/icon.png") => Some(Some(Request::Icon)),
        (Method::Get, "/font.woff2") => Some(Some(Request::Font)),
        (Method::Get, "/manifest.webmanifest") => Some(Some(Request::Manifest)),
        (Method::Post, "/api/play") => item_id(&params).map(|id| Some(Request::Play(id))),
        (Method::Get, "/api/sound") => item_id(&params).map(|id| Some(Request::Sound(id))),
        (Method::Get, "/api/image") => item_id(&params).map(|id| Some(Request::Image(id))),
        (Method::Post, "/api/stop") => Some(Some(Request::Stop)),
        (Method::Post, "/api/random") => Some(Some(Request::Random(
            param(&params, "cat").map(percent_decode).filter(|c| !c.is_empty()),
        ))),
        (Method::Post, "/api/target") => {
            Some(Some(Request::Target(param(&params, "id").map(percent_decode).filter(|c| !c.is_empty()))))
        }
        (Method::Get, "/api/videos") => param(&params, "q").map(|q| {
            let start = param(&params, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
            Some(Request::Videos(percent_decode(q), start))
        }),
        (Method::Get, "/api/gifs") => param(&params, "q").map(|q| Some(Request::Gifs(percent_decode(q)))),
        (Method::Post, "/api/clip/gif") => param(&params, "url").map(|u| Some(Request::ClipGif(percent_decode(u)))),
        (Method::Post, "/api/clip/link") => param(&params, "url")
            .map(|u| Some(Request::ClipLink(percent_decode(u), param(&params, "start").and_then(|s| s.parse().ok())))),
        (Method::Get, "/api/clip/media") => param(&params, "media")
            .map(|m| Some(Request::ClipMedia(percent_decode(m), param(&params, "sound") == Some("1")))),
        (Method::Post, "/api/clip/upload") => param(&params, "ext")
            .map(str::to_ascii_lowercase)
            .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(|ext| Some(Request::ClipUpload { ext, file: PathBuf::new() })),
        (Method::Post, "/api/clip/send") => param(&params, "media").map(|m| {
            let get = |k: &str| param(&params, k).map(percent_decode).filter(|v| !v.is_empty());
            Some(Request::ClipSend {
                media: percent_decode(m),
                title: get("title").unwrap_or_default(),
                to: get("to"),
                start: get("start").and_then(|s| s.parse().ok()),
                end: get("end").and_then(|s| s.parse().ok()),
                sound: get("sound"),
            })
        }),
        (Method::Post, "/api/sound/add") => {
            let get = |k| param(&params, k).map(percent_decode);
            let ext = get("ext").map(|e| e.to_lowercase()).filter(|e| SOUND_EXTENSIONS.contains(&e.as_str()));
            match (phone_uid(get("uid")), ext) {
                (Some(uid), Some(ext)) => Some(Some(Request::SoundAdd {
                    uid,
                    ext,
                    name: get("name").unwrap_or_default(),
                    emoji: get("emoji"),
                    category: get("cat"),
                    file: PathBuf::new(),
                })),
                _ => None,
            }
        }
        (Method::Post, "/api/sound/link") => {
            let get = |k| param(&params, k).map(percent_decode);
            match (phone_uid(get("uid")), get("url").filter(|u| u.starts_with("https://") || u.starts_with("http://"))) {
                (Some(uid), Some(url)) => Some(Some(Request::SoundLink { uid, url, name: get("name"), category: get("cat") })),
                _ => None,
            }
        }
        (Method::Post, "/api/sound/edit") => item_id(&params).and_then(|id| {
            let get = |k| param(&params, k).map(percent_decode);
            // Réglages illisibles : tout est refusé, plutôt qu'enregistré à moitié.
            let set = match get("set") {
                Some(s) => Some(serde_json::from_str(&s).ok()?),
                None => None,
            };
            Some(Some(Request::SoundEdit { id, name: get("name"), emoji: get("emoji"), category: get("cat"), set }))
        }),
        (Method::Get, "/api/sound/info") => item_id(&params).map(|id| Some(Request::SoundInfo(id))),
        (Method::Get, "/api/sound/preview") => item_id(&params).and_then(|id| {
            let set = serde_json::from_str(&percent_decode(param(&params, "set")?)).ok()?;
            Some(Some(Request::SoundPreview(id, set)))
        }),
        (Method::Post, "/api/sound/remove") => item_id(&params).map(|id| Some(Request::SoundRemove(id))),
        (Method::Get, "/api/freesound") => Some(Some(Request::FreesoundKey)),
        (Method::Get, "/api/clip") => item_id(&params).map(|id| Some(Request::Clip(id))),
        (Method::Get, "/api/clip/image") => item_id(&params).map(|id| Some(Request::ClipImage(id))),
        (Method::Post, "/api/clip/resend") => item_id(&params).map(|id| {
            let get = |k: &str| param(&params, k).map(percent_decode).filter(|v| !v.is_empty());
            Some(Request::ClipResend { id, title: get("title").unwrap_or_default(), to: get("to") })
        }),
        _ => None,
    };
    Ok(action)
}

/// L'appli du téléphone cherche ce PC à une nouvelle adresse (`/api/hello`).
/// Elle n'envoie pas le code, qui pourrait tomber chez un autre appareil :
/// elle donne un nombre au hasard, et cette réponse montre qu'on a le code
/// sans le dire. Même calcul dans l'appli (Pc.java).
fn proof(token: &str, nonce: &str) -> String {
    crate::share::key_of(format!("{token}:{nonce}").as_bytes())
}

fn hello(method: &Method, url: &str, token: &str) -> Option<String> {
    let (path, params) = parse_url(url);
    let nonce = param(&params, "n").filter(|n| n.len() == 32 && n.bytes().all(|c| c.is_ascii_alphanumeric()))?;
    (*method == Method::Get && path == "/api/hello" && !token.is_empty()).then(|| proof(token, nonce))
}

fn respond(mut request: tiny_http::Request, token: &str, handler: &Handler) {
    use std::io::Read;
    // Une fois la réponse partie, tiny_http réserve d'un coup la place de tout ce
    // qui a été annoncé sans être lu : une taille folle fermerait la soundboard,
    // même envoyée sans le code. On laisse donc cette demande en plan.
    let announced = request.body_length().unwrap_or(0) as u64;
    if announced > MAX_UPLOAD {
        std::mem::forget(request);
        return;
    }
    if let Some(proof) = hello(request.method(), request.url(), token) {
        return send(request, 200, "text/plain", proof);
    }
    let mut route = route(request.method(), request.url(), token);
    // Fichier envoyé par le téléphone : reçu ici, avec une limite de taille.
    let upload = match &mut route {
        Ok(Some(Some(Request::ClipUpload { ext, file }))) => Some((ext.clone(), file, MAX_UPLOAD)),
        Ok(Some(Some(Request::SoundAdd { ext, file, .. }))) => Some((ext.clone(), file, MAX_SOUND_UPLOAD)),
        _ => None,
    };
    if let Some((ext, file, max)) = upload {
        *file = uploads().join(format!("{}.{ext}", new_token()));
        let mut body = request.as_reader().take(max + 1);
        let got = std::fs::create_dir_all(uploads())
            .and_then(|()| std::fs::File::create(&*file))
            .and_then(|mut f| std::io::copy(&mut body, &mut f));
        let error = match got {
            Ok(size) if size > max => Some(format!("fichier trop lourd ({} Mo au plus)", max / 1024 / 1024)),
            Ok(size) if size < announced => Some("fichier mal reçu (coupé en route)".to_string()),
            Ok(_) => None,
            Err(e) => Some(format!("fichier mal reçu ({e})")),
        };
        if let Some(e) = error {
            let _ = std::fs::remove_file(&*file);
            return send(request, 400, "application/json", serde_json::json!({ "error": e }).to_string());
        }
    } else {
        // Rien d'autre n'attend de contenu : lu par petits bouts et jeté.
        let _ = std::io::copy(&mut request.as_reader().take(MAX_UPLOAD), &mut std::io::sink());
    }
    match route {
        Err(()) => send(
            request,
            403,
            "text/html; charset=utf-8",
            "<meta name=viewport content='width=device-width'><p style='font:16px sans-serif;padding:20px'>Code invalide : rescanne le QR code dans les réglages de la soundboard.</p>".into(),
        ),
        Ok(None) => send(request, 404, "text/plain; charset=utf-8", "introuvable".into()),
        Ok(Some(None)) => send(request, 200, "text/html; charset=utf-8", page()),
        Ok(Some(Some(file @ (Request::Icon | Request::Font)))) => {
            let (data, kind) = if file == Request::Icon { (ICON, "image/png") } else { (FONT, "font/woff2") };
            let response = Response::from_data(data)
                .with_header(header("Content-Type", kind))
                .with_header(header("Cache-Control", "max-age=86400"));
            let _ = request.respond(response);
        }
        Ok(Some(Some(Request::Manifest))) => send(request, 200, "application/manifest+json", manifest(token)),
        Ok(Some(Some(action))) => match handler(action) {
            Ok(Reply::Json(value)) => send(request, 200, "application/json", value.to_string()),
            // Le navigateur reconnaît lui-même le format du fichier.
            Ok(Reply::File(file)) => {
                let response = Response::from_file(file)
                    .with_header(header("Content-Type", "application/octet-stream"))
                    // L'adresse change avec le fichier (paramètre `v`).
                    .with_header(header("Cache-Control", "max-age=86400"));
                let _ = request.respond(response);
            }
            Ok(Reply::Wav(data)) => {
                let response = Response::from_data(data)
                    .with_header(header("Content-Type", "audio/wav"))
                    .with_header(header("Cache-Control", "no-store"));
                let _ = request.respond(response);
            }
            Err(e) => send(request, 400, "application/json", serde_json::json!({ "error": e }).to_string()),
        },
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn page() -> String {
    PAGE.replace(EMOJI_TAG, &format!("<script>{EMOJI}</script>"))
}

/// Manifeste de la page : nom, icône et ouverture en plein écran une fois
/// ajoutée à l'écran d'accueil. Le code secret reste dans les adresses.
fn manifest(token: &str) -> String {
    serde_json::json!({
        "name": "Soundboard",
        "short_name": "Soundboard",
        "start_url": format!("/?t={token}"),
        "scope": "/",
        "display": "standalone",
        "background_color": "#ffffff",
        "theme_color": "#ffffff",
        "icons": [{ "src": format!("/icon.png?t={token}"), "sizes": "256x256", "type": "image/png" }],
    })
    .to_string()
}

/// Adresse à ouvrir sur le téléphone (IP du PC sur le réseau local).
pub fn page_url(port: u16, token: &str) -> Option<String> {
    let ip = local_ip_address::local_ip().ok()?;
    Some(format!("http://{ip}:{port}/?t={token}"))
}

/// QR code de l'adresse, en SVG.
pub fn qr_svg(url: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(url.as_bytes()).map_err(|e| e.to_string())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .build())
}

pub fn new_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_need_the_token() {
        let t = "abc123";
        assert_eq!(route(&Method::Get, "/", t), Err(()));
        assert_eq!(route(&Method::Get, "/?t=wrong1", t), Err(()));
        assert_eq!(route(&Method::Get, "/?t=abc123", ""), Err(()));
        assert_eq!(route(&Method::Get, "/?t=abc123", t), Ok(Some(None)));
        assert_eq!(route(&Method::Get, "/api/state?t=abc123", t), Ok(Some(Some(Request::State))));
        assert_eq!(route(&Method::Get, "/icon.png?t=abc123", t), Ok(Some(Some(Request::Icon))));
        assert_eq!(route(&Method::Get, "/icon.png", t), Err(()));
        assert_eq!(route(&Method::Get, "/font.woff2?t=abc123", t), Ok(Some(Some(Request::Font))));
        assert!(manifest(t).contains("/?t=abc123"));
        assert!(page().contains("function autoEmoji") && !page().contains(EMOJI_TAG));
        assert_eq!(
            route(&Method::Post, "/api/play?t=abc123&id=1f2e-3d", t),
            Ok(Some(Some(Request::Play("1f2e-3d".into()))))
        );
        // Un identifiant bizarre est refusé.
        assert_eq!(route(&Method::Post, "/api/play?t=abc123&id=../x", t), Ok(None));
        assert_eq!(
            route(&Method::Get, "/api/sound?t=abc123&id=1f2e-3d", t),
            Ok(Some(Some(Request::Sound("1f2e-3d".into()))))
        );
        assert_eq!(route(&Method::Get, "/api/sound?t=abc123&id=../x", t), Ok(None));
        assert_eq!(route(&Method::Get, "/api/sound?id=1f2e-3d", t), Err(()));
        assert_eq!(route(&Method::Get, "/api/clip?t=abc123&id=a1", t), Ok(Some(Some(Request::Clip("a1".into())))));
        assert_eq!(route(&Method::Get, "/api/clip/image?t=abc123&id=a1", t), Ok(Some(Some(Request::ClipImage("a1".into())))));
        assert_eq!(route(&Method::Get, "/api/clip?t=abc123&id=..%2Fx", t), Ok(None));
        assert_eq!(route(&Method::Get, "/api/clip?id=a1", t), Err(()));
        assert_eq!(route(&Method::Get, "/api/clip/resend?t=abc123&id=a1", t), Ok(None));
        assert_eq!(
            route(&Method::Post, "/api/clip/resend?t=abc123&id=a1&title=Quand+%C3%A7a&to=", t),
            Ok(Some(Some(Request::ClipResend { id: "a1".into(), title: "Quand ça".into(), to: None })))
        );
        // Jouer demande un POST.
        assert_eq!(route(&Method::Get, "/api/play?t=abc123&id=a", t), Ok(None));
        assert_eq!(
            route(&Method::Post, "/api/random?t=abc123&cat=M%C3%A8mes+fun", t),
            Ok(Some(Some(Request::Random(Some("Mèmes fun".into())))))
        );
        assert_eq!(route(&Method::Post, "/api/random?cat=&t=abc123", t), Ok(Some(Some(Request::Random(None)))));
    }

    /// La même valeur est vérifiée dans l'appli (PcTest.java).
    #[test]
    fn sound_routes_from_the_app() {
        let t = "abc123";
        assert_eq!(
            route(&Method::Post, "/api/sound/add?t=abc123&uid=0a1b2c3d-4e5f&ext=MP3&name=Coin%20coin&emoji=%F0%9F%A6%86&cat=Memes", t),
            Ok(Some(Some(Request::SoundAdd {
                uid: "0a1b2c3d-4e5f".into(),
                ext: "mp3".into(),
                name: "Coin coin".into(),
                emoji: Some("🦆".into()),
                category: Some("Memes".into()),
                file: PathBuf::new(),
            })))
        );
        // Sans le code, numéro bizarre, format inconnu : refusé.
        assert_eq!(route(&Method::Post, "/api/sound/add?uid=0a1b2c3d-4e5f&ext=mp3", t), Err(()));
        assert_eq!(route(&Method::Post, "/api/sound/add?t=abc123&uid=..%2F..%2Fx1234567&ext=mp3", t), Ok(None));
        assert_eq!(route(&Method::Post, "/api/sound/add?t=abc123&uid=short&ext=mp3", t), Ok(None));
        assert_eq!(route(&Method::Post, "/api/sound/add?t=abc123&uid=0a1b2c3d-4e5f&ext=exe", t), Ok(None));
        assert_eq!(
            route(&Method::Post, "/api/sound/link?t=abc123&uid=0a1b2c3d-4e5f&url=https%3A%2F%2Fvm.tiktok.com%2FZM1", t),
            Ok(Some(Some(Request::SoundLink {
                uid: "0a1b2c3d-4e5f".into(),
                url: "https://vm.tiktok.com/ZM1".into(),
                name: None,
                category: None
            })))
        );
        assert_eq!(route(&Method::Post, "/api/sound/link?t=abc123&uid=0a1b2c3d-4e5f&url=file%3A%2F%2Fc%3A", t), Ok(None));
        assert_eq!(
            route(&Method::Post, "/api/sound/edit?t=abc123&id=a1&name=Bruh&cat=", t),
            Ok(Some(Some(Request::SoundEdit { id: "a1".into(), name: Some("Bruh".into()), emoji: None, category: Some(String::new()), set: None })))
        );
        assert_eq!(route(&Method::Post, "/api/sound/remove?t=abc123&id=a1", t), Ok(Some(Some(Request::SoundRemove("a1".into())))));
        assert_eq!(route(&Method::Get, "/api/freesound?t=abc123", t), Ok(Some(Some(Request::FreesoundKey))));
        assert_eq!(route(&Method::Get, "/api/freesound", t), Err(()));
    }

    #[test]
    fn editor_routes() {
        let t = "abc123";
        assert_eq!(route(&Method::Get, "/api/sound/info?t=abc123&id=a1", t), Ok(Some(Some(Request::SoundInfo("a1".into())))));
        let set = "%7B%22start_ms%22%3A250%2C%22end_ms%22%3Anull%2C%22volume%22%3A1.5%2C%22cuts%22%3A%5B%7B%22from_ms%22%3A500%2C%22to_ms%22%3A900%7D%5D%2C%22fx%22%3A%7B%22speed%22%3A2%7D%7D";
        let want = SoundSet {
            start_ms: 250,
            end_ms: None,
            cuts: vec![crate::cuts::Cut { from_ms: 500, to_ms: 900 }],
            volume: 1.5,
            fx: crate::sound_fx::SoundFx { speed: 2.0, ..Default::default() },
        };
        assert_eq!(
            route(&Method::Get, &format!("/api/sound/preview?t=abc123&id=a1&set={set}"), t),
            Ok(Some(Some(Request::SoundPreview("a1".into(), want.clone()))))
        );
        assert_eq!(
            route(&Method::Post, &format!("/api/sound/edit?t=abc123&id=a1&set={set}"), t),
            Ok(Some(Some(Request::SoundEdit { id: "a1".into(), name: None, emoji: None, category: None, set: Some(want) })))
        );
        // Réglages illisibles ou absents : rien n'est fait.
        assert_eq!(route(&Method::Post, "/api/sound/edit?t=abc123&id=a1&name=x&set=%7B", t), Ok(None));
        assert_eq!(route(&Method::Get, "/api/sound/preview?t=abc123&id=a1", t), Ok(None));
        assert_eq!(route(&Method::Get, "/api/sound/info?id=a1", t), Err(()));
        assert_eq!(
            route(&Method::Get, "/api/clip/media?t=abc123&media=C%3A%5Cx.mp4&sound=1", t),
            Ok(Some(Some(Request::ClipMedia("C:\\x.mp4".into(), true))))
        );
        assert_eq!(
            route(&Method::Post, "/api/clip/link?t=abc123&url=https%3A%2F%2Fyoutu.be%2Fx&start=90", t),
            Ok(Some(Some(Request::ClipLink("https://youtu.be/x".into(), Some(90.0)))))
        );
    }

    #[test]
    fn proves_the_token_without_giving_it() {
        let (t, n) = ("0123456789abcdef0123456789abcdef", "00112233445566778899aabbccddeeff");
        let url = format!("/api/hello?n={n}");
        assert_eq!(hello(&Method::Get, &url, t).unwrap(), "54570ef5e1f2e7ffd67401ca");
        assert_eq!(hello(&Method::Get, &url, ""), None);
        assert_eq!(hello(&Method::Get, "/api/hello?n=court", t), None);
        assert_eq!(hello(&Method::Get, &format!("/api/state?n={n}"), t), None);
    }

    #[test]
    fn survives_broken_requests() {
        use std::io::{Read, Write};
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = got.clone();
        let handler: Handler = Arc::new(move |r| {
            if let Request::ClipUpload { file, .. } | Request::SoundAdd { file, .. } = r {
                seen.lock().unwrap().push(std::fs::read(&file).unwrap());
                std::fs::remove_file(file).unwrap();
            }
            Ok(Reply::Json(Value::Null))
        });
        let phone = PhoneServer::start(0, "abc123".into(), handler).unwrap();
        let port = phone.port;
        let ask = |head: &str, body: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            write!(s, "POST {head}\r\nConnection: close\r\n\r\n{body}").unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut answer = String::new();
            let _ = s.read_to_string(&mut answer);
            answer.split(' ').nth(1).unwrap_or_default().to_string()
        };
        // Tailles folles, avec ou sans le code : pas de réponse, mais l'app reste là.
        for size in ["1000000000000000", "9223372036854775808", "300000000"] {
            for url in ["/", "/api/clip/upload?t=abc123&ext=png"] {
                assert_eq!(ask(&format!("{url} HTTP/1.1\r\nContent-Length: {size}"), "abc"), "");
            }
        }
        // Contenu inattendu, puis fichier entier, coupé en route, et en morceaux.
        let upload = "/api/clip/upload?t=abc123&ext=png HTTP/1.1";
        assert_eq!(ask("/ HTTP/1.1\r\nContent-Length: 5000", &"x".repeat(5000)), "403");
        assert_eq!(ask(&format!("{upload}\r\nContent-Length: 5000"), &"x".repeat(5000)), "200");
        assert_eq!(ask(&format!("{upload}\r\nContent-Length: 5000"), &"x".repeat(4000)), "400");
        assert_eq!(ask(&format!("{upload}\r\nTransfer-Encoding: chunked"), "3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"), "200");
        // Un son du téléphone : coupé en route, refusé ; plus de 60 Mo, pas lu.
        let sound = "/api/sound/add?t=abc123&uid=0a1b2c3d-4e5f&ext=mp3 HTTP/1.1";
        assert_eq!(ask(&format!("{sound}\r\nContent-Length: 5000"), &"x".repeat(4000)), "400");
        assert_eq!(ask(&format!("{sound}\r\nContent-Length: 3"), "mp3"), "200");
        assert_eq!(*got.lock().unwrap(), [vec![b'x'; 5000], b"abcde".to_vec(), b"mp3".to_vec()]);
        assert_eq!(std::fs::read_dir(uploads()).unwrap().count(), 0);
    }

    /// Trop de demandes à la fois : les suivantes sont refusées tout de
    /// suite (503) au lieu d'ouvrir des fils sans fin ; les autres passent.
    #[test]
    fn too_many_requests_at_once_are_turned_away() {
        use std::io::{Read, Write};
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wait = release.clone();
        let handler: Handler = Arc::new(move |_| {
            while !wait.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(Reply::Json(Value::Null))
        });
        let phone = PhoneServer::start(0, "abc123".into(), handler).unwrap();
        let port = phone.port;
        let send = || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET /api/state?t=abc123 HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
            s
        };
        let busy: Vec<TcpStream> = (0..MAX_ACTIVE).map(|_| send()).collect();
        // Le temps que le serveur les prenne toutes.
        thread::sleep(Duration::from_millis(300));
        let mut extra = send();
        let mut answer = String::new();
        extra.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
        release.store(true, Ordering::Relaxed);
        for mut s in busy {
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        }
        // Place libérée : ça répond de nouveau.
        let mut again = send();
        let mut answer = String::new();
        again.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }

    /// Des demandes qui plantent ne doivent pas garder leur place : sinon le
    /// téléphone ne répond plus jusqu'au redémarrage de l'appli.
    #[test]
    fn a_crashing_request_gives_its_slot_back() {
        use std::io::{Read, Write};
        let handler: Handler = Arc::new(|_| panic!("panne voulue par le test"));
        let phone = PhoneServer::start(0, "abc123".into(), handler).unwrap();
        let ask = |url: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", phone.port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(s, "GET {url} HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
            let mut answer = String::new();
            let _ = s.read_to_string(&mut answer);
            answer
        };
        for _ in 0..MAX_ACTIVE + 1 {
            ask("/api/state?t=abc123");
        }
        thread::sleep(Duration::from_millis(100));
        let answer = ask("/?t=abc123");
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }

    /// Un réglage changé ne doit pas déplacer la page sur un autre port.
    #[test]
    fn restarts_on_the_same_port() {
        use std::io::{Read, Write};
        let start = |port| PhoneServer::start(port, "abc123".into(), Arc::new(|_| Ok(Reply::Json(Value::Null))));
        let mut phone = start(0).unwrap();
        let port = phone.port;
        for _ in 0..20 {
            drop(phone);
            phone = start(port).unwrap();
            // Et c'est bien le nouveau qui répond, dès la première demande.
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET /api/state?t=abc123 HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        }
    }

    #[test]
    fn makes_qr() {
        let svg = qr_svg("http://192.168.1.20:7878/?t=0123456789abcdef0123456789abcdef").unwrap();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
    }
}
