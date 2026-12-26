package io.github.seboulo.soundboard;

import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.MalformedURLException;
import java.net.URL;
import java.net.UnknownHostException;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.UUID;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Le PC auquel l'appli est reliée : l'adresse et le code du QR code. */
final class Pc {
    private static final Pattern LINK =
            Pattern.compile("http://(\\d{1,3}(?:\\.\\d{1,3}){3})(?::(\\d{1,5}))?/?\\?t=([0-9a-zA-Z]{8,64})");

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
        int port = m.group(2) == null ? 80 : Integer.parseInt(m.group(2));
        if (port < 1 || port > 65_535) return null;
        String[] parts = m.group(1).split("\\.");
        byte[] ip = new byte[4];
        for (int i = 0; i < 4; i++) {
            int part = Integer.parseInt(parts[i]);
            if (part > 255) return null;
            ip[i] = (byte) part;
        }
        try {
            // Une page web peut ouvrir l'appli avec l'adresse de son choix :
            // on n'accepte qu'un appareil du réseau local. (Pas getByName : il
            // interroge Internet pour une adresse mal écrite.)
            InetAddress address = InetAddress.getByAddress(ip);
            if (!address.isSiteLocalAddress() && !address.isLoopbackAddress()) return null;
            return new Pc("http://" + address.getHostAddress() + (port == 80 ? "" : ":" + port), m.group(3));
        } catch (UnknownHostException e) {
            return null;
        }
    }

    String link() {
        return base + "/?t=" + token;
    }

    /**
     * Cherche ce PC à une autre adresse : la box lui en donne parfois une
     * nouvelle. Seulement si le téléphone ({@code mine} : ses adresses) est sur
     * le même réseau que lui, et sans jamais envoyer le code.
     *
     * @return le PC à sa nouvelle adresse, ou {@code null}
     */
    Pc search(Collection<String> mine) throws InterruptedException {
        URL url = url("");
        String network = url.getHost().substring(0, url.getHost().lastIndexOf('.') + 1);
        if (mine.stream().noneMatch(a -> a.startsWith(network))) return null;
        String port = url.getPort() < 0 ? "" : ":" + url.getPort();
        List<Callable<Pc>> tries = new ArrayList<>();
        for (int i = 1; i < 255; i++) {
            Pc pc = new Pc("http://" + network + i + port, token);
            tries.add(() -> {
                if (!pc.knowsTheCode()) throw new IOException("un autre appareil");
                return pc;
            });
        }
        ExecutorService threads = Executors.newFixedThreadPool(48);
        try {
            return threads.invokeAny(tries);
        } catch (ExecutionException e) {
            return null;
        } finally {
            threads.shutdownNow();
        }
    }

    /** Vrai si l'appareil à cette adresse prouve qu'il a le code (phone.rs, {@code hello}). */
    private boolean knowsTheCode() throws IOException {
        String nonce = UUID.randomUUID().toString().replace("-", "");
        HttpURLConnection c = (HttpURLConnection) url("/api/hello?n=" + nonce).openConnection();
        c.setConnectTimeout(1_000);
        c.setReadTimeout(1_500);
        c.setInstanceFollowRedirects(false);
        c.setRequestProperty("Connection", "close");
        try {
            if (c.getResponseCode() != 200) return false;
            byte[] answer = new byte[24];
            new DataInputStream(c.getInputStream()).readFully(answer);
            return new String(answer, StandardCharsets.US_ASCII).equals(proof(token, nonce));
        } finally {
            c.disconnect();
        }
    }

    /** Montre que l'on a le code, sans le donner. Même calcul que {@code proof} dans phone.rs. */
    static String proof(String token, String nonce) {
        try {
            byte[] hash = MessageDigest.getInstance("SHA-256").digest((token + ":" + nonce).getBytes(StandardCharsets.UTF_8));
            StringBuilder hex = new StringBuilder();
            for (int i = 0; i < 12; i++) hex.append(String.format("%02x", hash[i]));
            return hex.toString();
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e); // présent sur tous les Android
        }
    }

    private URL url(String pathAndQuery) {
        try {
            return new URL(base + pathAndQuery);
        } catch (MalformedURLException e) {
            throw new AssertionError(e); // l'adresse a été vérifiée par parse()
        }
    }

    /**
     * Envoie une demande de la page (chemin et paramètres déjà encodés).
     *
     * @param body fichier à joindre, ou {@code null}
     */
    HttpURLConnection send(String method, String pathAndQuery, InputStream body) throws IOException {
        return send(method, pathAndQuery, body, -1, 120_000); // récupérer une vidéo prend jusqu'à une minute
    }

    /**
     * Comme {@link #send(String, String, InputStream)}, avec la taille du
     * fichier quand on la connaît : le PC voit alors un envoi coupé en route
     * et le refuse, au lieu de garder un son tronqué.
     */
    HttpURLConnection send(String method, String pathAndQuery, InputStream body, long length, int timeout) throws IOException {
        HttpURLConnection c = (HttpURLConnection) url(pathAndQuery).openConnection();
        c.setConnectTimeout(2_000);
        c.setReadTimeout(timeout);
        c.setInstanceFollowRedirects(false);
        // Une connexion gardée puis coupée ferait renvoyer la demande : un son
        // lancé deux fois s'arrête aussitôt.
        c.setRequestProperty("Connection", "close");
        c.setRequestMethod(method);
        if (method.equals("POST")) {
            c.setDoOutput(true);
            if (body == null) c.setFixedLengthStreamingMode(0);
            else if (length >= 0) c.setFixedLengthStreamingMode(length);
            else c.setChunkedStreamingMode(64 * 1024);
            try (OutputStream out = c.getOutputStream()) {
                byte[] part = new byte[64 * 1024];
                for (int n; body != null && (n = body.read(part)) > 0; ) out.write(part, 0, n);
            }
        }
        return c;
    }
}
