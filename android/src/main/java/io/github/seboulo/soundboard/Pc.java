package io.github.seboulo.soundboard;

import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URL;
import java.net.UnknownHostException;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Le PC auquel l'appli est reliée : l'adresse et le code du QR code. */
final class Pc {
    private static final Pattern LINK =
            Pattern.compile("http://(\\d{1,3}(?:\\.\\d{1,3}){3})(:\\d{1,5})?/?\\?t=([0-9a-zA-Z]{8,64})");

    final String base;
    final String token;

    private Pc(String base, String token) {
        this.base = base;
        this.token = token;
    }

    /** Lit l'adresse du QR code ; {@code null} si ce n'en est pas une. */
    static Pc parse(String link) {
        if (link == null) return null;
        Matcher m = LINK.matcher(link.trim());
        if (!m.matches()) return null;
        try {
            // Une page web peut ouvrir l'appli avec l'adresse de son choix :
            // on n'accepte qu'un appareil du réseau local.
            InetAddress ip = InetAddress.getByName(m.group(1));
            if (!ip.isSiteLocalAddress() && !ip.isLoopbackAddress()) return null;
        } catch (UnknownHostException e) {
            return null;
        }
        String port = m.group(2) == null ? "" : m.group(2);
        return new Pc("http://" + m.group(1) + port, m.group(3));
    }

    String link() {
        return base + "/?t=" + token;
    }

    /** Envoie une demande de la page (chemin et paramètres déjà encodés). */
    HttpURLConnection send(String method, String pathAndQuery) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(base + pathAndQuery).openConnection();
        c.setConnectTimeout(2_000);
        c.setReadTimeout(120_000); // récupérer une vidéo prend jusqu'à une minute
        c.setInstanceFollowRedirects(false);
        // Une connexion gardée puis coupée ferait renvoyer la demande : un son
        // lancé deux fois s'arrête aussitôt.
        c.setRequestProperty("Connection", "close");
        c.setRequestMethod(method);
        if (method.equals("POST")) {
            c.setDoOutput(true);
            c.setFixedLengthStreamingMode(0);
            c.getOutputStream().close();
        }
        return c;
    }
}
