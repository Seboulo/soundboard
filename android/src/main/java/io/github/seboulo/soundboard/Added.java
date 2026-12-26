package io.github.seboulo.soundboard;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

/**
 * Les sons ajoutés sur le téléphone, rangés dans la mémoire privée de l'appli
 * (pas dans la page : Android peut vider ce que garde une page). Chacun reste
 * ici jusqu'à ce que le PC l'ait reçu et que la page en ait copié sa version ;
 * il est donc jouable tout de suite, avec ou sans le PC.
 *
 * <p>La liste est écrite d'un coup (fichier temporaire puis renommé) : une
 * appli tuée en pleine écriture garde l'ancienne liste, jamais une moitié.
 */
final class Added {
    /** Un son ajouté ici. Les champs suivent la liste écrite dans {@code added.json}. */
    static final class Entry {
        String uid;
        String name;
        String emoji;
        String cat;
        /** Format du fichier ; {@code null} pour un lien que seul le PC sait lire. */
        String ext;
        /** Empreinte du fichier, même calcul que {@code share::key_of} sur le PC. */
        String key;
        /** D'où il vient (résultat de recherche ou lien) : le même ajout deux fois n'en fait qu'un. */
        String url;
        /** Numéro du son sur le PC, une fois reçu. */
        String pc;
        /** Le PC l'avait déjà : un seul son gardé. */
        boolean duplicate;
        /** Nom, emoji ou onglet changés après l'envoi : à redire au PC. */
        boolean dirty;
        /** Le PC l'a refusé (lien privé…) : on ne réessaie plus tout seul. */
        String error;
        long added;

        boolean isLink() {
            return ext == null;
        }

        boolean waiting() {
            return pc == null && error == null;
        }

        JSONObject json() throws JSONException {
            return new JSONObject().put("uid", uid).put("name", name).put("emoji", emoji).put("cat", cat)
                    .put("ext", ext).put("key", key).put("url", url).put("pc", pc)
                    .put("duplicate", duplicate).put("dirty", dirty).put("error", error).put("added", added);
        }

        static Entry from(JSONObject o) {
            Entry e = new Entry();
            e.uid = o.optString("uid");
            e.name = o.optString("name", "Son");
            e.emoji = text(o, "emoji");
            e.cat = text(o, "cat");
            e.ext = text(o, "ext");
            e.key = text(o, "key");
            e.url = text(o, "url");
            e.pc = text(o, "pc");
            e.duplicate = o.optBoolean("duplicate");
            e.dirty = o.optBoolean("dirty");
            e.error = text(o, "error");
            e.added = o.optLong("added");
            return e;
        }

        private static String text(JSONObject o, String k) {
            return o.isNull(k) ? null : o.optString(k, null);
        }
    }

    private final File dir;
    private final File list;
    private final List<Entry> entries = new ArrayList<>();

    Added(File dir) {
        this.dir = dir;
        this.list = new File(dir, "added.json");
        dir.mkdirs();
        boolean read = load();
        // Restes d'un ajout interrompu (appli tuée en plein téléchargement) ;
        // les sons eux-mêmes restent si la liste n'a pas pu être lue.
        File[] files = dir.listFiles();
        for (File f : files == null ? new File[0] : files) {
            boolean orphan = read && f.isFile() && !f.equals(list) && find(uidOf(f)) == null;
            if (f.getName().endsWith(".part") || f.getName().endsWith(".tmp") || orphan) f.delete();
        }
    }

    private static String uidOf(File f) {
        String n = f.getName();
        int dot = n.indexOf('.');
        return dot < 0 ? n : n.substring(0, dot);
    }

    /** Faux si la liste existe mais ne se lit pas. */
    private boolean load() {
        entries.clear();
        if (!list.isFile()) return true;
        try {
            JSONArray a = new JSONArray(new String(Files.readAllBytes(list.toPath()), StandardCharsets.UTF_8));
            for (int i = 0; i < a.length(); i++) {
                Entry e = Entry.from(a.getJSONObject(i));
                if (e.uid != null && !e.uid.isEmpty()) entries.add(e);
            }
            return true;
        } catch (IOException | JSONException e) {
            entries.clear();
            return false;
        }
    }

    private void save() throws IOException {
        File tmp = new File(dir, "added.json.tmp");
        try (FileOutputStream out = new FileOutputStream(tmp)) {
            out.write(toJson().toString().getBytes(StandardCharsets.UTF_8));
            out.getFD().sync();
        }
        if (!tmp.renameTo(list)) throw new IOException("liste des sons ajoutés non écrite");
    }

    synchronized JSONArray toJson() {
        JSONArray a = new JSONArray();
        try {
            for (Entry e : entries) a.put(e.json());
        } catch (JSONException e) {
            throw new AssertionError(e);
        }
        return a;
    }

    synchronized List<Entry> all() {
        List<Entry> copy = new ArrayList<>();
        for (Entry e : entries) copy.add(copyOf(e));
        return copy;
    }

    private static Entry copyOf(Entry e) {
        try {
            return Entry.from(e.json());
        } catch (JSONException x) {
            throw new AssertionError(x);
        }
    }

    synchronized Entry find(String uid) {
        for (Entry e : entries) if (e.uid.equals(uid)) return copyOf(e);
        return null;
    }

    /** Déjà ajouté : même fichier, ou même lien. */
    synchronized Entry same(String key, String url) {
        for (Entry e : entries) {
            if (key != null && key.equals(e.key)) return copyOf(e);
            if (url != null && url.equals(e.url)) return copyOf(e);
        }
        return null;
    }

    /** Le fichier d'un son ajouté. */
    File file(Entry e) {
        return new File(dir, e.uid + "." + e.ext);
    }

    /** Un fichier en cours de réception, à donner ensuite à {@link #add}. */
    File part() {
        return new File(dir, UUID.randomUUID() + ".part");
    }

    /**
     * Range un son reçu dans {@code part} (ou un lien, {@code part} et
     * {@code ext} à {@code null}). Si le même est déjà là, c'est lui qui est
     * rendu et {@code part} est effacé.
     */
    synchronized Entry add(File part, String ext, String url, String name, String emoji, String cat) throws IOException {
        String key = part == null ? null : keyOf(part);
        Entry known = same(key, url);
        if (known != null) {
            if (part != null) part.delete();
            return known;
        }
        Entry e = new Entry();
        e.uid = UUID.randomUUID().toString();
        e.name = clean(name, 80, "Son");
        e.emoji = clean(emoji, 8, null);
        e.cat = clean(cat, 30, null);
        e.ext = ext;
        e.key = key;
        e.url = url;
        e.added = System.currentTimeMillis();
        if (part != null && !part.renameTo(file(e))) {
            part.delete();
            throw new IOException("fichier non rangé");
        }
        entries.add(e);
        try {
            save();
        } catch (IOException x) {
            entries.remove(e);
            if (part != null) file(e).delete();
            throw x;
        }
        return copyOf(e);
    }

    static String clean(String s, int max, String otherwise) {
        if (s == null) return otherwise;
        s = s.trim();
        if (s.codePointCount(0, s.length()) > max) s = s.substring(0, s.offsetByCodePoints(0, max)).trim();
        return s.isEmpty() ? otherwise : s;
    }

    /** Nom, emoji, onglet : {@code null} laisse tel quel, vide enlève (le nom reste). */
    synchronized Entry edit(String uid, String name, String emoji, String cat) throws IOException {
        Entry e = live(uid);
        if (e == null) return null;
        if (name != null) e.name = clean(name, 80, e.name);
        if (emoji != null) e.emoji = clean(emoji, 8, null);
        if (cat != null) e.cat = clean(cat, 30, null);
        if (e.pc != null) e.dirty = true;
        save();
        return copyOf(e);
    }

    private Entry live(String uid) {
        for (Entry e : entries) if (e.uid.equals(uid)) return e;
        return null;
    }

    /** Le PC l'a reçu (ou l'avait déjà). */
    synchronized void sent(String uid, String pcId, boolean duplicate) throws IOException {
        Entry e = live(uid);
        if (e == null) return;
        e.pc = pcId;
        e.duplicate = duplicate;
        e.error = null;
        save();
    }

    synchronized void edited(String uid) throws IOException {
        Entry e = live(uid);
        if (e != null && e.dirty) {
            e.dirty = false;
            save();
        }
    }

    synchronized void refused(String uid, String error) throws IOException {
        Entry e = live(uid);
        if (e == null) return;
        e.error = error;
        save();
    }

    synchronized void retry(String uid) throws IOException {
        Entry e = live(uid);
        if (e != null && e.error != null) {
            e.error = null;
            save();
        }
    }

    /**
     * Oublie ce son et son fichier : retiré, ou bien la page a copié la
     * version du PC. Un changement pas encore redit au PC le garde.
     */
    synchronized boolean forget(String uid, boolean onlyIfDone) throws IOException {
        Entry e = live(uid);
        if (e == null) return true;
        if (onlyIfDone && (e.pc == null || e.dirty)) return false;
        entries.remove(e);
        save();
        if (e.ext != null) file(e).delete();
        return true;
    }

    synchronized int waiting() {
        int n = 0;
        for (Entry e : entries) if (e.waiting() || e.dirty) n++;
        return n;
    }

    /** Même empreinte que le PC ({@code share::key_of}) : 12 premiers octets du SHA-256, en hexa. */
    static String keyOf(File f) throws IOException {
        try {
            MessageDigest sha = MessageDigest.getInstance("SHA-256");
            try (java.io.InputStream in = new java.io.FileInputStream(f)) {
                byte[] part = new byte[64 * 1024];
                for (int n; (n = in.read(part)) > 0; ) sha.update(part, 0, n);
            }
            byte[] hash = sha.digest();
            StringBuilder hex = new StringBuilder();
            for (int i = 0; i < 12; i++) hex.append(String.format("%02x", hash[i]));
            return hex.toString();
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }
}
