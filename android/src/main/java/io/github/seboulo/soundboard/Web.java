package io.github.seboulo.soundboard;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Recherche de sons sur Internet, faite par le téléphone lui-même : elle marche
 * sans le PC, en Wi-Fi comme en 4G. Mêmes sources et même lecture des pages que
 * le PC (online.rs). Rien d'autre ne part sur Internet.
 */
final class Web {
    static final String MYINSTANTS = "https://www.myinstants.com";
    static final String FREESOUND = "https://freesound.org/apiv2/search/text/";
    static final String FREESOUND_CDN = "https://cdn.freesound.org/previews/";
    /** Un son pèse rarement plus de quelques Mo : au-delà, c'est autre chose. */
    static final long MAX_BYTES = 50L * 1024 * 1024;

    private static final Pattern PLAY = Pattern.compile("play\\(\\s*'(/media/sounds/[^']+?)'");
    private static final Pattern NAME = Pattern.compile("<a[^>]*href=\"/[a-z]{2}/instant/[^\"]*\"[^>]*>([^<]+)</a>");

    /** Un résultat : le nom et l'adresse du fichier (MP3). */
    static final class Found {
        final String name;
        final String url;

        Found(String name, String url) {
            this.name = name;
            this.url = url;
        }

        JSONObject json() throws JSONException {
            return new JSONObject().put("name", name).put("url", url);
        }
    }

    /** Erreur à montrer telle quelle : la phrase dit quoi faire. */
    static final class Refused extends Exception {
        final String code;

        Refused(String message) {
            this(message, "");
        }

        Refused(String message, String code) {
            super(message);
            this.code = code;
        }
    }

    private Web() {}

    // ---------- Lecture des résultats ----------

    /** Page de résultats de MyInstants : chaque bouton « play » est suivi du lien vers le son. */
    static List<Found> parseMyInstants(String html) {
        List<Found> out = new ArrayList<>();
        Matcher play = PLAY.matcher(html);
        List<int[]> spots = new ArrayList<>();
        List<String> paths = new ArrayList<>();
        while (play.find()) {
            spots.add(new int[] {play.start(), play.end()});
            paths.add(play.group(1));
        }
        for (int i = 0; i < paths.size(); i++) {
            int end = i + 1 < spots.size() ? spots.get(i + 1)[0] : html.length();
            Matcher name = NAME.matcher(html.substring(spots.get(i)[1], end));
            String label = name.find() ? decode(name.group(1).trim()) : "";
            if (label.isEmpty()) label = nameFromPath(paths.get(i));
            String url = MYINSTANTS + paths.get(i);
            boolean seen = false;
            for (Found f : out) seen |= f.url.equals(url);
            if (!seen) out.add(new Found(label, url));
        }
        return out;
    }

    /** Réponse de l'API Freesound : on ne garde que les aperçus MP3 de son site. */
    static List<Found> parseFreesound(String json) throws Refused {
        List<Found> out = new ArrayList<>();
        try {
            JSONArray results = new JSONObject(json).optJSONArray("results");
            for (int i = 0; results != null && i < results.length(); i++) {
                JSONObject r = results.getJSONObject(i);
                JSONObject previews = r.optJSONObject("previews");
                if (previews == null) continue;
                String url = previews.optString("preview-hq-mp3", previews.optString("preview-lq-mp3", ""));
                if (!url.startsWith(FREESOUND_CDN)) continue;
                out.add(new Found(stripExtension(r.optString("name", "Son")), url));
            }
        } catch (JSONException e) {
            throw new Refused("Réponse de Freesound illisible : réessaie dans un instant");
        }
        return out;
    }

    private static String nameFromPath(String path) {
        String file = path.substring(path.lastIndexOf('/') + 1);
        if (file.endsWith(".mp3")) file = file.substring(0, file.length() - 4);
        return file.replace('_', ' ').replace('-', ' ');
    }

    private static String decode(String s) {
        return s.replace("&#39;", "'").replace("&#x27;", "'").replace("&quot;", "\"")
                .replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    }

    /** Les noms Freesound sont souvent des noms de fichiers (« bark.wav »). */
    static String stripExtension(String name) {
        String lower = name.toLowerCase(Locale.ROOT);
        for (String ext : new String[] {".wav", ".mp3", ".ogg", ".flac", ".aiff", ".aif", ".m4a"}) {
            if (lower.endsWith(ext)) return name.substring(0, name.length() - ext.length()).replace('_', ' ').replace('-', ' ').trim();
        }
        return name.trim();
    }

    // ---------- Ce que l'on accepte ----------

    /** Adresse d'un résultat de recherche : seulement les fichiers des deux sites. */
    static boolean searchResult(String url) {
        return url != null && (url.startsWith(MYINSTANTS + "/media/sounds/") || url.startsWith(FREESOUND_CDN));
    }

    /** Lien dont seul le PC sait tirer le son (yt-dlp), comme {@code sound_site} dans youtube.rs. */
    static boolean needsPc(String url) {
        String host = host(url);
        if (host == null) return false;
        return is(host, "youtube.com") || is(host, "youtu.be") || is(host, "instagram.com")
                || is(host, "tiktok.com") || is(host, "x.com") || is(host, "twitter.com");
    }

    static boolean spotify(String url) {
        String host = host(url);
        return host != null && is(host, "spotify.com");
    }

    private static boolean is(String host, String domain) {
        return host.equals(domain) || host.endsWith("." + domain);
    }

    /** Le nom de domaine d'un lien http(s), en minuscules ; {@code null} sinon. */
    static String host(String url) {
        if (url == null) return null;
        try {
            URI u = new URI(url.trim());
            if (!"https".equalsIgnoreCase(u.getScheme()) && !"http".equalsIgnoreCase(u.getScheme())) return null;
            return u.getHost() == null ? null : u.getHost().toLowerCase(Locale.ROOT);
        } catch (URISyntaxException e) {
            return null;
        }
    }

    /** Le premier lien d'un texte partagé (« Regarde ça ! https://vm.tiktok.com/… »). */
    static String firstLink(String text) {
        if (text == null) return null;
        Matcher m = Pattern.compile("https?://[^\\s\"'<>]+").matcher(text);
        return m.find() ? m.group().replaceAll("[).,!?]+$", "") : null;
    }

    /**
     * Le format d'un son d'après ses premiers octets, sous le nom d'extension
     * que le PC accepte ; {@code null} si ce n'en est pas un qu'il sait lire.
     */
    static String sniff(byte[] head, int n) {
        if (n >= 12 && ascii(head, 0, "RIFF") && ascii(head, 8, "WAVE")) return "wav";
        if (n >= 4 && ascii(head, 0, "fLaC")) return "flac";
        if (n >= 4 && ascii(head, 0, "OggS")) {
            // Opus dans un Ogg : le PC ne le lit pas.
            String start = new String(head, 0, Math.min(n, 80), StandardCharsets.ISO_8859_1);
            return start.contains("OpusHead") ? null : "ogg";
        }
        if (n >= 8 && ascii(head, 4, "ftyp")) return "m4a";
        if (n >= 3 && ascii(head, 0, "ID3")) return "mp3";
        if (n >= 2 && (head[0] & 0xff) == 0xff && (head[1] & 0xe0) == 0xe0) {
            // Même début pour l'AAC brut (ADTS, couche 00) et le MP3.
            return (head[1] & 0x06) == 0 ? "aac" : "mp3";
        }
        return null;
    }

    private static boolean ascii(byte[] b, int at, String text) {
        for (int i = 0; i < text.length(); i++) if (b[at + i] != text.charAt(i)) return false;
        return true;
    }

    // ---------- Internet ----------

    private static HttpURLConnection open(String url) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(8_000);
        c.setReadTimeout(20_000);
        c.setRequestProperty("User-Agent", "Soundboard-Android/" + BuildConfig.VERSION_NAME);
        return c;
    }

    private static String text(HttpURLConnection c) throws IOException {
        try (InputStream in = c.getInputStream()) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            copy(in, out, 5L * 1024 * 1024);
            return out.toString("UTF-8");
        }
    }

    private static String enc(String s) {
        try {
            return URLEncoder.encode(s, "UTF-8");
        } catch (java.io.UnsupportedEncodingException e) {
            throw new AssertionError(e);
        }
    }

    static List<Found> searchMyInstants(String query, int page) throws Refused {
        HttpURLConnection c = null;
        try {
            c = open(MYINSTANTS + "/fr/search/?name=" + enc(query) + "&page=" + Math.max(1, page));
            int status = c.getResponseCode();
            if (status == 404) return new ArrayList<>(); // après la dernière page
            if (status != 200) throw new Refused("MyInstants ne répond pas. Réessaie, ou passe sur Freesound.", "down");
            return parseMyInstants(text(c));
        } catch (IOException e) {
            throw new Refused("Pas d'Internet, ou MyInstants ne répond pas. Réessaie dans un instant.", "down");
        } finally {
            if (c != null) c.disconnect();
        }
    }

    static List<Found> searchFreesound(String query, int page, String key) throws Refused {
        if (key == null || key.isEmpty()) {
            throw new Refused("Freesound a besoin de ta clé. Mets-la dans les réglages du PC : l'appli la récupère au prochain contact.", "nokey");
        }
        HttpURLConnection c = null;
        try {
            c = open(FREESOUND + "?query=" + enc(query) + "&page=" + Math.max(1, page)
                    + "&page_size=20&fields=id,name,previews&token=" + enc(key));
            int status = c.getResponseCode();
            if (status == 404) return new ArrayList<>();
            if (status == 401 || status == 403) throw new Refused("Clé Freesound refusée : vérifie-la dans les réglages du PC.", "nokey");
            if (status != 200) throw new Refused("Freesound ne répond pas. Réessaie, ou passe sur MyInstants.", "down");
            return parseFreesound(text(c));
        } catch (IOException e) {
            throw new Refused("Pas d'Internet, ou Freesound ne répond pas. Réessaie dans un instant.", "down");
        } finally {
            if (c != null) c.disconnect();
        }
    }

    /** Télécharge un fichier dans {@code out}, 50 Mo au plus. */
    static void download(String url, OutputStream out) throws Refused, IOException {
        HttpURLConnection c = open(url);
        c.setReadTimeout(60_000);
        try {
            int status;
            try {
                status = c.getResponseCode();
            } catch (IOException e) {
                throw new Refused("Pas d'Internet, ou le site ne répond pas. Réessaie dans un instant.", "down");
            }
            if (status != 200) throw new Refused("Le site ne donne pas ce son (erreur " + status + "). Essaie un autre résultat.", "down");
            if (c.getContentLengthLong() > MAX_BYTES) throw new Refused("Ce son pèse plus de 50 Mo : trop lourd.", "big");
            try (InputStream in = c.getInputStream()) {
                copy(in, out, MAX_BYTES);
            }
        } finally {
            c.disconnect();
        }
    }

    /** Copie au plus {@code max} octets ; au-delà, refus. */
    static long copy(InputStream in, OutputStream out, long max) throws IOException, TooBig {
        byte[] part = new byte[64 * 1024];
        long total = 0;
        for (int n; (n = in.read(part)) > 0; ) {
            total += n;
            if (total > max) throw new TooBig();
            out.write(part, 0, n);
        }
        return total;
    }

    /** Fichier plus lourd que permis. */
    static final class TooBig extends IOException {
        TooBig() {
            super("trop lourd");
        }
    }
}
