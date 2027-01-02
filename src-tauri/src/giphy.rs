//! Images de memes pour illustrer les sons, cherchées sur GIPHY.
//!
//! Tenor (la base de GIF de Discord) n'est plus ouverte aux autres apps
//! depuis 2026 ; GIPHY demande une clé personnelle gratuite, comme Freesound.
//! Pour chaque image on garde deux fichiers : une version fixe (affichée sur
//! le pad) et une version animée (jouée pendant le son).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const SEARCH: &str = "https://api.giphy.com/v1/gifs/search";
const MAX_IMAGE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GifResult {
    pub title: String,
    /// Petite image fixe, pour la liste de choix.
    pub still: String,
    /// Petite image animée.
    pub anim: String,
    /// Image animée plus grande (pour un extrait envoyé à un pote).
    pub big: String,
}

#[derive(Deserialize)]
struct Page {
    data: Vec<Gif>,
}

#[derive(Deserialize)]
struct Gif {
    #[serde(default)]
    title: String,
    images: HashMap<String, Rendition>,
}

#[derive(Deserialize)]
struct Rendition {
    url: Option<String>,
    webp: Option<String>,
}

/// Seules les images hébergées par GIPHY sont téléchargées.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or("");
    host == "giphy.com" || host.ends_with(".giphy.com")
}

/// GIPHY refuse (414) les recherches de plus de 50 caractères.
const MAX_QUERY: usize = 50;

/// Raccourcit un nom de son en recherche GIPHY : sans ce qui est entre
/// parenthèses ou crochets, sans ponctuation, coupé entre deux mots.
pub fn clean_query(name: &str) -> String {
    let mut kept = String::new();
    let mut depth = 0u32;
    for c in name.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => kept.push(c),
            _ => {}
        }
    }
    // Tout était entre parenthèses : on garde quand même les mots.
    if kept.trim().is_empty() {
        kept = name.to_string();
    }
    let words = kept
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '’'))
        .filter(|w| !w.is_empty());
    let mut out = String::new();
    for w in words {
        let len = out.chars().count() + usize::from(!out.is_empty()) + w.chars().count();
        if len > MAX_QUERY {
            if out.is_empty() {
                out = w.chars().take(MAX_QUERY).collect();
            }
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Mots qui décrivent le fichier plutôt que le son (« Bruh Sound Effect HD »
/// cherche « Bruh ») : GIPHY ne renvoie sinon que des GIF de haut-parleurs.
const NOISE: &[&str] = &[
    "sfx", "fx", "soundeffect", "soundeffects", "bruitage", "bruitages", "meme", "memes", "hd", "hq", "4k", "1080p",
    "720p", "official", "officiel", "officielle", "audio", "mp3", "wav", "ogg", "lyrics", "paroles", "tiktok",
    "youtube", "earrape", "ringtone", "sonnerie", "download", "télécharger", "telecharger", "extended", "version",
    "loud", "boosted", "compilation",
];
/// Suites de mots à enlever entières (seuls, ces mots ont un sens).
const NOISE_PAIRS: &[[&str; 2]] = &[
    ["sound", "effect"],
    ["sound", "effects"],
    ["effet", "sonore"],
    ["effets", "sonores"],
    ["bass", "boosted"],
    ["no", "copyright"],
    ["sans", "copyright"],
    ["free", "download"],
];
/// Petits mots qui ne disent rien de l'image cherchée.
const STOP: &[&str] = &[
    "de", "du", "des", "le", "la", "les", "un", "une", "et", "en", "au", "aux", "l", "d", "c", "j", "qu", "the",
    "an", "of", "and", "to", "in", "on", "son", "sons", "sound", "sounds", "effect", "effet", "bruit", "est", "es",
    "ce", "ca", "cette", "ces", "parce", "notre", "votre", "je", "tu", "il", "elle", "nous", "vous", "ils", "me", "te", "se", "ne", "pas", "qui",
    "que", "quoi", "moi", "toi", "mon", "ton", "ma", "ta", "sa", "mais", "pour", "avec", "dans", "sur", "par", "ou",
    "si", "ai", "as", "a", "i", "you", "he", "she", "it", "is", "are", "my", "your", "for", "with", "that", "this",
    "gif",
];

/// Minuscules sans accents, pour comparer des mots.
fn fold(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'À' | 'Â' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'î' | 'ï' | 'í' | 'Î' | 'Ï' => 'i',
            'ô' | 'ö' | 'ó' | 'Ô' | 'Ö' => 'o',
            'ù' | 'û' | 'ü' | 'ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// Les mots parlants d'un texte (« C'est l'électricien » : « électricien »).
fn telling(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2 && !STOP.contains(&fold(w).as_str()))
        .collect()
}

/// Recherche faite pour illustrer un son tout seul : son nom sans ce qui
/// parle du fichier, et une version plus courte (ses deux premiers mots
/// parlants) si la première ne trouve rien qui lui ressemble.
pub fn auto_queries(name: &str) -> (String, Option<String>) {
    let cleaned = clean_query(name);
    let words: Vec<&str> = cleaned.split(' ').filter(|w| !w.is_empty()).collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = fold(words[i]);
        if let Some(next) = words.get(i + 1) {
            let next = fold(next);
            if NOISE_PAIRS.iter().any(|[a, b]| *a == w && *b == next) {
                i += 2;
                continue;
            }
        }
        // Un numéro seul (« Bruh 2 », « #3 ») ne sert pas l'image.
        let number = w.chars().all(|c| c.is_ascii_digit());
        if !NOISE.contains(&w.as_str()) && !number {
            kept.push(words[i]);
        }
        i += 1;
    }
    // Rien n'est resté (« Sound Effect ») : on garde le nom tel quel.
    if kept.is_empty() {
        return (cleaned, None);
    }
    let full = kept.join(" ");
    let words = telling(&full);
    let short = (!words.is_empty()).then(|| words[..words.len().min(2)].join(" ")).filter(|s| *s != full);
    (full, short)
}

/// Recherche d'après les paroles entendues dans le son : la première phrase
/// qui dit quelque chose, entière si elle est courte, sinon ses trois
/// premiers mots parlants. Rien si elle ne contient que des petits mots.
pub fn speech_query(heard: &str) -> Option<String> {
    let sentence = heard.split(['.', '!', '?', '…', '\n']).find(|s| !telling(s).is_empty())?;
    let whole = clean_query(sentence);
    if whole.split(' ').count() <= 4 {
        return Some(whole);
    }
    let words = telling(sentence);
    Some(clean_query(&words[..words.len().min(3)].join(" ")))
}

/// Part des mots parlants de la recherche qu'on retrouve dans le titre du GIF
/// (0 à 1).
fn likeness(query: &str, title: &str) -> f32 {
    let title: Vec<String> = title.split(|c: char| !c.is_alphanumeric()).map(fold).filter(|w| !w.is_empty()).collect();
    let mut words: Vec<String> = telling(query).into_iter().map(fold).collect();
    words.sort();
    words.dedup();
    if words.is_empty() {
        return 0.0;
    }
    let found = words
        .iter()
        .filter(|w| title.iter().any(|t| t == *w || (w.chars().count() >= 4 && t.starts_with(w.as_str()))))
        .count();
    found as f32 / words.len() as f32
}

/// En dessous, le GIF n'a sans doute rien à voir : le son garde son emoji.
/// GIPHY renvoie toujours quelque chose, même quand il ne connaît pas.
const SURE: f32 = 0.5;

/// Le GIF dont le titre reprend le plus de mots de la recherche (au moins la
/// moitié) ; à égalité, celui que GIPHY met le plus haut.
pub fn best(query: &str, results: Vec<GifResult>) -> Option<GifResult> {
    rank(query, results, 1).into_iter().next().filter(|r| likeness(query, &r.title) >= SURE)
}

/// Classe des GIF : ceux dont le titre reprend le plus de mots d'abord, sinon
/// dans l'ordre de GIPHY ; un même GIF n'apparaît qu'une fois.
pub fn rank(query: &str, results: Vec<GifResult>, limit: usize) -> Vec<GifResult> {
    let mut seen = std::collections::HashSet::new();
    let mut scored: Vec<(f32, GifResult)> =
        results.into_iter().filter(|r| seen.insert(r.anim.clone())).map(|r| (likeness(query, &r.title), r)).collect();
    // Tri stable : à égalité, l'ordre de GIPHY reste.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, r)| r).collect()
}

/// Mélange deux listes, une image de chaque à tour de rôle, sans doublon.
fn interleave(a: Vec<GifResult>, b: Vec<GifResult>, limit: usize) -> Vec<GifResult> {
    let mut seen = std::collections::HashSet::new();
    let (mut a, mut b) = (a.into_iter(), b.into_iter());
    let mut out = Vec::new();
    loop {
        let pair = [a.next(), b.next()];
        if pair.iter().all(Option::is_none) {
            break;
        }
        out.extend(pair.into_iter().flatten().filter(|r| seen.insert(r.anim.clone())));
    }
    out.truncate(limit);
    out
}

/// Quelques images pour un son, à choisir d'un clic : la recherche d'après
/// son nom nettoyé, et celle d'après ses paroles (si l'appli les a
/// entendues), ou la version courte du nom s'il en faut plus.
pub async fn suggest(name: &str, heard: Option<&str>, key: &str, limit: usize) -> Result<Vec<GifResult>, String> {
    let (full, short) = auto_queries(name);
    let mut results = search(&full, key, limit as u32).await?;
    if let Some(speech) = heard.and_then(speech_query).filter(|s| fold(s) != fold(&full)) {
        let said = search(&speech, key, limit as u32).await.unwrap_or_default();
        return Ok(interleave(rank(&full, results, limit), rank(&speech, said, limit), limit));
    }
    if results.len() < limit {
        if let Some(short) = &short {
            results.extend(search(short, key, limit as u32).await.unwrap_or_default());
        }
    }
    Ok(rank(&full, results, limit))
}

/// Choisit l'image d'un son d'après son nom (une ou deux recherches). Rien
/// si aucun GIF ne lui ressemble.
pub async fn pick_by_name(name: &str, key: &str) -> Result<Option<GifResult>, String> {
    let (full, short) = auto_queries(name);
    if let Some(r) = best(&full, search(&full, key, 10).await?) {
        return Ok(Some(r));
    }
    match short {
        Some(short) => Ok(best(&short, search(&short, key, 10).await?)),
        None => Ok(None),
    }
}

/// Choisit l'image d'un son d'après ses paroles (une recherche).
pub async fn pick_by_speech(heard: &str, key: &str) -> Result<Option<GifResult>, String> {
    match speech_query(heard) {
        Some(q) => Ok(best(&q, search(&q, key, 10).await?)),
        None => Ok(None),
    }
}

pub async fn search(query: &str, key: &str, limit: u32) -> Result<Vec<GifResult>, String> {
    let query = clean_query(query);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let res = crate::online::client()?
        .get(SEARCH)
        .query(&[
            ("api_key", key),
            ("q", query.as_str()),
            ("limit", &limit.clamp(1, 24).to_string()),
            ("rating", "pg-13"),
            ("lang", "fr"),
        ])
        .send()
        .await
        .map_err(|e| format!("recherche d'images impossible : {e}"))?;
    match res.status().as_u16() {
        401 | 403 => return Err("clé GIPHY refusée : vérifie-la dans les réglages".into()),
        429 => return Err("trop de recherches GIPHY pour l'instant, réessaie dans une heure".into()),
        _ => {}
    }
    let body = res
        .error_for_status()
        .map_err(|e| format!("recherche d'images impossible : {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    parse(&body)
}

pub fn parse(json: &str) -> Result<Vec<GifResult>, String> {
    let page: Page = serde_json::from_str(json).map_err(|e| format!("réponse GIPHY illisible : {e}"))?;
    Ok(page
        .data
        .into_iter()
        .filter_map(|g| {
            let pick = |names: &[&str], webp: bool| {
                names.iter().find_map(|n| {
                    let r = g.images.get(*n)?;
                    let url = if webp { r.webp.clone().or(r.url.clone()) } else { r.url.clone() };
                    url.filter(|u| allowed(u))
                })
            };
            let anim = pick(&["fixed_height_small", "fixed_height", "downsized"], true)?;
            let still = pick(&["fixed_height_small_still", "fixed_height_still", "downsized_still"], false)
                .unwrap_or_else(|| anim.clone());
            let big = pick(&["downsized_medium", "downsized", "fixed_height"], false).unwrap_or_else(|| anim.clone());
            Some(GifResult { title: g.title, still, anim, big })
        })
        .collect())
}

/// Télécharge une image GIPHY ; renvoie ses octets et son extension.
pub async fn download(url: &str) -> Result<(Vec<u8>, &'static str), String> {
    if !allowed(url) {
        return Err("adresse d'image non autorisée".into());
    }
    let mut res = crate::online::client()?
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("téléchargement de l'image impossible : {e}"))?;
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_IMAGE {
            return Err("image trop grosse".into());
        }
    }
    let ext = image_ext(&data).ok_or("ce fichier n'est pas une image")?;
    Ok((data, ext))
}

/// Reconnaît le format d'après les premiers octets (on ne se fie pas au nom).
pub fn image_ext(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"GIF8") {
        Some("gif")
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("webp")
    } else if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_long_names() {
        let q = clean_query("Rabbi Jacob (Bande originale du film \"Les aventures de Rabbi Jacob\")");
        assert_eq!(q, "Rabbi Jacob");
        let long = clean_query("un deux trois quatre cinq six sept huit neuf dix onze douze treize");
        assert!(long.chars().count() <= MAX_QUERY && long.starts_with("un deux"));
        assert_eq!(clean_query("(juste ça !)"), "juste ça");
        assert_eq!(clean_query("C'est l'heure — \"bruh\" !!"), "C'est l'heure bruh");
        assert_eq!(clean_query("a".repeat(80).as_str()).len(), MAX_QUERY);
        assert_eq!(clean_query("!!!"), "");
    }

    #[test]
    fn auto_queries_drop_file_words() {
        assert_eq!(auto_queries("Bruh Sound Effect #2 (HD)"), ("Bruh".into(), None));
        assert_eq!(auto_queries("Vine Boom Sound Effect").0, "Vine Boom");
        assert_eq!(auto_queries("Effet sonore de la chèvre qui crie").0, "de la chèvre qui crie");
        assert_eq!(auto_queries("Effet sonore de la chèvre qui crie").1.as_deref(), Some("chèvre crie"));
        assert_eq!(auto_queries("Sound Effect"), ("Sound Effect".into(), None));
        assert_eq!(auto_queries("Non non non"), ("Non non non".into(), Some("Non non".into())));
        assert_eq!(auto_queries("Le Dîner de cons - Juste Leblanc").0, "Le Dîner de cons Juste Leblanc");
    }

    fn gif(title: &str) -> GifResult {
        GifResult { title: title.into(), still: String::new(), anim: title.into(), big: String::new() }
    }

    #[test]
    fn best_prefers_matching_titles() {
        let pick = best("chèvre qui crie", vec![gif("Speaker GIF"), gif("Screaming Goat GIF"), gif("Chevre Crie GIF by Ferme")]);
        assert_eq!(pick.map(|r| r.title), Some("Chevre Crie GIF by Ferme".into()));
        assert_eq!(best("Zidane Félicitations", vec![gif("Happy Dog"), gif("Zidane GIF")]).map(|r| r.title), Some("Zidane GIF".into()));
        // Rien ne ressemble, ou un mot sur trois seulement : pas d'image.
        assert!(best("bruh", vec![gif("A"), gif("B")]).is_none());
        assert!(best("purée pleine face", vec![gif("Funny Face GIF")]).is_none());
        // Que des petits mots : rien ne peut le prouver.
        assert!(best("C'est moi", vec![gif("C'est Moi GIF")]).is_none());
        assert!(best("bruh", vec![]).is_none());
    }

    #[test]
    fn searches_what_is_said() {
        assert_eq!(speech_query("Combien ?").as_deref(), Some("Combien"));
        assert_eq!(speech_query("Moi, je. Parce que c'est notre projet !").as_deref(), Some("projet"));
        assert_eq!(speech_query("C'est l'électricien !").as_deref(), Some("C'est l'électricien"));
        assert_eq!(speech_query("C'est moi."), None);
        assert_eq!(speech_query(""), None);
    }

    #[test]
    fn mixes_name_and_speech() {
        let r = interleave(vec![gif("a"), gif("b"), gif("c")], vec![gif("x"), gif("a")], 4);
        assert_eq!(r.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(), ["a", "x", "b", "c"]);
    }

    #[test]
    fn rank_puts_matches_first_without_duplicates() {
        let r = rank("chèvre crie", vec![gif("Speaker"), gif("Chevre GIF"), gif("Speaker"), gif("chèvre crie")], 10);
        let titles: Vec<_> = r.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["chèvre crie", "Chevre GIF", "Speaker"]);
        assert_eq!(rank("x", vec![gif("a"), gif("b"), gif("c")], 2).len(), 2);
    }

    #[test]
    fn parses_search() {
        let json = r#"{"data":[
          {"title":"Bruh GIF","images":{
            "fixed_height_small":{"url":"https://media2.giphy.com/media/a/100.gif","webp":"https://media2.giphy.com/media/a/100.webp"},
            "fixed_height_small_still":{"url":"https://media2.giphy.com/media/a/100_s.gif"}}},
          {"title":"no small","images":{"fixed_height":{"url":"https://media0.giphy.com/media/b/200.gif"}}},
          {"title":"evil","images":{"fixed_height_small":{"url":"https://evil.example/x.gif"}}}
        ],"pagination":{},"meta":{"status":200}}"#;
        let r = parse(json).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].anim, "https://media2.giphy.com/media/a/100.webp");
        assert_eq!(r[0].still, "https://media2.giphy.com/media/a/100_s.gif");
        assert_eq!(r[1].still, r[1].anim);
    }

    #[test]
    fn only_giphy_hosts() {
        assert!(allowed("https://media1.giphy.com/media/x/100.gif"));
        assert!(!allowed("http://media1.giphy.com/x.gif"));
        assert!(!allowed("https://giphy.com.evil.net/x.gif"));
        assert!(!allowed("https://evil.net/?u=giphy.com"));
    }

    #[test]
    fn sniffs_formats() {
        assert_eq!(image_ext(b"GIF89a..."), Some("gif"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(b"<html>"), None);
    }
}
