//! Contrôle depuis un téléphone : une petite page web servie sur le réseau
//! local. L'adresse contient un code secret (`t=`) sans lequel rien ne
//! répond, pour que les autres appareils du réseau ne puissent pas jouer de
//! sons.

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use tiny_http::{Header, Method, Response, Server};

const PAGE: &str = include_str!("../../ui/phone.html");
const EMOJI: &str = include_str!("../../ui/emoji.js");
/// Balise de la page remplacée par le script lui-même : tout tient en une
/// demande, avec le code secret.
const EMOJI_TAG: &str = r#"<script src="emoji.js"></script>"#;
/// Icône de la page posée sur l'écran d'accueil du téléphone.
const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");

/// Ce que la page du téléphone demande à l'app.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// Sons, onglets et sons en cours.
    State,
    /// Icône et manifeste, pour « Ajouter à l'écran d'accueil ».
    Icon,
    Manifest,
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
    ClipLink(String),
    ClipUpload { ext: String, file: PathBuf },
    /// Extraits : envoyer ce qui a été préparé.
    ClipSend { media: String, title: String, to: Option<String>, start: Option<f64>, sound: Option<String> },
    /// Un extrait gardé ou de l'historique, en vidéo, et son image.
    Clip(String),
    ClipImage(String),
    /// Le renvoyer à un pote (None : à tout le salon).
    ClipResend { id: String, title: String, to: Option<String> },
}

/// Photo ou vidéo envoyée depuis le téléphone (allégée ensuite, voir
/// `clip::from_upload`) : une minute filmée en pèse souvent une centaine de Mo.
const MAX_UPLOAD: u64 = 250 * 1024 * 1024;

/// Ce que l'app répond.
pub enum Reply {
    Json(Value),
    /// Fichier du PC (son, image ou vidéo), envoyé tel quel.
    File(std::fs::File),
    /// Son recalculé (découpe, effets), en WAV.
    Wav(Vec<u8>),
}

pub type Handler = Arc<dyn Fn(Request) -> Result<Reply, String> + Send + Sync>;

pub struct PhoneServer {
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
}

impl PhoneServer {
    pub fn start(port: u16, token: String, handler: Handler) -> Result<Self, String> {
        let server = Arc::new(
            Server::http(("0.0.0.0", port))
                .map_err(|e| format!("le port {port} est déjà pris par un autre programme ({e})"))?,
        );
        let srv = server.clone();
        let thread = thread::Builder::new()
            .name("phone".into())
            .spawn(move || {
                // Une requête par fil : récupérer une vidéo (jusqu'à une minute)
                // ne doit pas bloquer « Tout arrêter » ni les sons.
                for request in srv.incoming_requests() {
                    let (token, handler) = (token.clone(), handler.clone());
                    let _ = thread::Builder::new()
                        .name("phone-req".into())
                        .spawn(move || respond(request, &token, &handler));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            server,
            thread: Some(thread),
        })
    }
}

impl Drop for PhoneServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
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
        (Method::Post, "/api/clip/link") => param(&params, "url").map(|u| Some(Request::ClipLink(percent_decode(u)))),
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
                sound: get("sound"),
            })
        }),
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
    if let Some(proof) = hello(request.method(), request.url(), token) {
        return send(request, 200, "text/plain", proof);
    }
    let mut route = route(request.method(), request.url(), token);
    // Fichier envoyé par le téléphone : reçu ici, avec une limite de taille.
    if let Ok(Some(Some(Request::ClipUpload { ext, file }))) = &mut route {
        use std::io::Read;
        *file = std::env::temp_dir().join(format!("soundboard-{}.{ext}", new_token()));
        let mut body = request.as_reader().take(MAX_UPLOAD + 1);
        let got = std::fs::File::create(&*file).and_then(|mut f| std::io::copy(&mut body, &mut f));
        let error = match got {
            Ok(size) if size <= MAX_UPLOAD => None,
            Ok(_) => Some("fichier trop lourd (250 Mo au plus)".to_string()),
            Err(e) => Some(format!("fichier mal reçu ({e})")),
        };
        if let Some(e) = error {
            let _ = std::fs::remove_file(&*file);
            return send(request, 400, "application/json", serde_json::json!({ "error": e }).to_string());
        }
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
        Ok(Some(Some(Request::Icon))) => {
            let response = Response::from_data(ICON)
                .with_header(header("Content-Type", "image/png"))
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
    fn proves_the_token_without_giving_it() {
        let (t, n) = ("0123456789abcdef0123456789abcdef", "00112233445566778899aabbccddeeff");
        let url = format!("/api/hello?n={n}");
        assert_eq!(hello(&Method::Get, &url, t).unwrap(), "54570ef5e1f2e7ffd67401ca");
        assert_eq!(hello(&Method::Get, &url, ""), None);
        assert_eq!(hello(&Method::Get, "/api/hello?n=court", t), None);
        assert_eq!(hello(&Method::Get, &format!("/api/state?n={n}"), t), None);
    }

    #[test]
    fn makes_qr() {
        let svg = qr_svg("http://192.168.1.20:7878/?t=0123456789abcdef0123456789abcdef").unwrap();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
    }
}
