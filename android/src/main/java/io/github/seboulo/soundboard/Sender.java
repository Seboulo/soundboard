package io.github.seboulo.soundboard;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.UnsupportedEncodingException;
import java.net.HttpURLConnection;
import java.net.URLEncoder;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * La file d'attente vers le PC : chaque son ajouté sur le téléphone part, un
 * par un, dès que le PC répond. Une coupure arrête la tournée, la suivante
 * reprend le même son depuis le début. Le PC reconnaît un son déjà reçu à son
 * numéro ({@code uid}) ou à son contenu : il n'est jamais ajouté deux fois.
 */
final class Sender {
    interface Target {
        /** Le PC relié, ou {@code null}. */
        Pc pc();

        /** La file a changé : la page se met à jour. */
        void changed();
    }

    /** Le PC n'a pas encore cette version : ces envois attendent sa mise à jour. */
    volatile boolean oldPc;
    /** Le son en train de partir. */
    volatile String sending;

    private final Added added;
    private final Target target;
    private final ExecutorService one = Executors.newSingleThreadExecutor();
    private final AtomicBoolean queued = new AtomicBoolean();
    /** Le PC a dit « pas maintenant » (un autre lien en cours) : on attend un peu. */
    private final Map<String, Long> later = new ConcurrentHashMap<>();

    Sender(Added added, Target target) {
        this.added = added;
        this.target = target;
    }

    /** Lance une tournée, sauf si une autre attend déjà son tour. */
    void kick() {
        if (added.waiting() == 0 || !queued.compareAndSet(false, true)) return;
        one.execute(() -> {
            queued.set(false);
            round();
        });
    }

    /** Une tournée ; s'arrête au premier signe que le PC n'est plus là. */
    void round() {
        for (Added.Entry e : added.all()) {
            Pc pc = target.pc();
            if (pc == null) return;
            Long wait = later.get(e.uid);
            if (wait != null && wait > System.currentTimeMillis()) continue;
            try {
                if (e.waiting()) {
                    sending = e.uid;
                    target.changed();
                    send(pc, e);
                } else if (e.pc != null && e.dirty) {
                    edit(pc, e);
                } else {
                    continue;
                }
            } catch (IOException x) {
                return; // PC parti : la prochaine tournée reprendra ici
            } finally {
                sending = null;
            }
            target.changed();
        }
    }

    private void send(Pc pc, Added.Entry e) throws IOException {
        String query = "uid=" + enc(e.uid) + "&name=" + enc(e.name) + "&emoji=" + enc(e.emoji) + "&cat=" + enc(e.cat);
        HttpURLConnection c;
        if (e.isLink()) {
            // Le PC télécharge la vidéo et en tire le son : plusieurs minutes parfois.
            c = pc.send("POST", "/api/sound/link?t=" + pc.token + "&" + query + "&url=" + enc(e.url), null, -1, 15 * 60_000);
        } else {
            java.io.File file = added.file(e);
            try (InputStream body = new FileInputStream(file)) {
                c = pc.send("POST", "/api/sound/add?t=" + pc.token + "&" + query + "&ext=" + e.ext, body, file.length(), 120_000);
            }
        }
        Answer a = answer(c);
        if (a.status == 200) {
            String id = a.body.optString("id", "");
            if (id.isEmpty()) throw new IOException("réponse inattendue");
            added.sent(e.uid, id, a.body.optBoolean("duplicate"));
            later.remove(e.uid);
        } else if (a.status == 400) {
            String error = a.body.optString("error", "le PC a refusé ce son");
            if (error.contains("déjà en train")) later.put(e.uid, System.currentTimeMillis() + 20_000);
            else added.refused(e.uid, error);
        } else {
            if (a.status == 404) oldPc = true;
            throw new IOException("PC : erreur " + a.status);
        }
    }

    private void edit(Pc pc, Added.Entry e) throws IOException {
        String query = "id=" + enc(e.pc) + "&name=" + enc(e.name) + "&emoji=" + enc(e.emoji) + "&cat=" + enc(e.cat);
        Answer a = answer(pc.send("POST", "/api/sound/edit?t=" + pc.token + "&" + query, null, 0, 10_000));
        if (a.status == 200) added.edited(e.uid);
        // Supprimé sur le PC entre-temps : il part aussi d'ici.
        else if (a.status == 400) added.forget(e.uid, false);
        else throw new IOException("PC : erreur " + a.status);
    }

    /** Retire du PC un son qui venait d'ici ; erreur si le PC ne répond pas. */
    void remove(Added.Entry e) throws IOException {
        Pc pc = target.pc();
        if (pc == null) throw new IOException("aucun PC");
        Answer a = answer(pc.send("POST", "/api/sound/remove?t=" + pc.token + "&id=" + enc(e.pc), null, 0, 10_000));
        if (a.status != 200) throw new IOException("PC : erreur " + a.status);
    }

    /** La clé Freesound du PC ({@code null} : pas de clé ; exception : PC absent). */
    static String freesoundKey(Pc pc) throws IOException {
        Answer a = answer(pc.send("GET", "/api/freesound?t=" + pc.token, null, 0, 8_000));
        if (a.status != 200) throw new IOException("PC : erreur " + a.status);
        String key = a.body.isNull("key") ? "" : a.body.optString("key", "").trim();
        return key.isEmpty() ? null : key;
    }

    private static final class Answer {
        int status;
        JSONObject body;
    }

    private static Answer answer(HttpURLConnection c) throws IOException {
        Answer a = new Answer();
        try {
            a.status = c.getResponseCode();
            InputStream in = a.status < 400 ? c.getInputStream() : c.getErrorStream();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            if (in != null) {
                try (InputStream body = in) {
                    Web.copy(body, out, 1024 * 1024);
                }
            }
            try {
                a.body = new JSONObject(out.toString("UTF-8"));
            } catch (JSONException e) {
                a.body = new JSONObject();
            }
            return a;
        } finally {
            c.disconnect();
        }
    }

    /** Encodé pour l'adresse, espaces compris (le PC ne lit pas « + »). */
    static String enc(String s) {
        if (s == null) return "";
        try {
            return URLEncoder.encode(s, "UTF-8").replace("+", "%20");
        } catch (UnsupportedEncodingException e) {
            throw new AssertionError(e);
        }
    }
}
