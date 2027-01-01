package io.github.seboulo.soundboard;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.media.AudioManager;
import android.graphics.drawable.ColorDrawable;
import android.net.Uri;
import android.os.Build;
import android.database.Cursor;
import android.os.Bundle;
import android.provider.Settings;
import android.provider.OpenableColumns;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.webkit.JavascriptInterface;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Toast;

import com.google.mlkit.vision.barcode.common.Barcode;
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions;
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * La page du téléphone (ui/phone.html), rangée dans l'appli pour s'ouvrir même
 * sans le PC. La page garde elle-même les copies des sons ; l'appli ne fait que
 * transmettre ses demandes {@code /api/…} au PC.
 */
public class MainActivity extends Activity {
    /** Domaine réservé par Google à cet usage : il ne mène nulle part sur Internet. */
    static final String HOST = "appassets.androidplatform.net";

    private static final int CHOOSE_FILE = 1;

    WebView web;
    private volatile Pc pc;
    private final AtomicBoolean searching = new AtomicBoolean();
    /** La page attend un fichier de la galerie. */
    private ValueCallback<Uri[]> chooser;
    /** Le dernier fichier choisi : la page demande son envoi, l'appli le joint. */
    private volatile Uri chosen;
    /** Ce qu'une autre appli a partagé vers la soundboard (menu « Partager »). */
    private volatile Shared shared;
    /** Les sons ajoutés sur ce téléphone, et leur envoi au PC. */
    private Added added;
    private Sender sender;
    private volatile long keyAsked;
    /** Une mise à jour se télécharge ou attend la réponse d'Android. */
    private final AtomicBoolean updating = new AtomicBoolean();
    /** Parti autoriser l'installation dans les réglages d'Android : on reprend au retour. */
    private boolean updateAfterSettings;

    /** Un fichier ou un lien reçu par le menu « Partager ». */
    private static final class Shared {
        Uri file;
        String link;
        String type;
        String name;
    }

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        web.setWebViewClient(new Client());
        web.setWebChromeClient(new Files());
        web.addJavascriptInterface(new Bridge(), "Appli");
        setContentView(web);
        theme(prefs().getBoolean("dark", true));
        pc = Pc.parse(prefs().getString("pc", null));
        added = new Added(new File(getFilesDir(), "added"));
        sender = new Sender(added, new Sender.Target() {
            @Override
            public Pc pc() {
                return pc;
            }

            @Override
            public void changed() {
                runOnUiThread(() -> {
                    if (!isDestroyed()) web.evaluateJavascript("window.addedChanged?.()", null);
                });
            }
        });
        // Activité recréée (thème changé) ou rouverte depuis les applis récentes :
        // le lien a déjà été suivi, et relierait à une ancienne adresse.
        boolean again = (getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (saved == null && !again) {
            follow(getIntent().getData());
            receive(getIntent());
            installed(getIntent());
        }
        open();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        follow(intent.getData());
        installed(intent);
        if (receive(intent)) web.evaluateJavascript("window.shared?.()", null);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (updateAfterSettings) {
            updateAfterSettings = false;
            if (getPackageManager().canRequestPackageInstalls()) update();
            else updateState("error", "Sans cette autorisation, Android ne laisse pas l'appli se mettre à jour.");
        }
    }

    // ---------- Mise à jour de l'appli ----------

    /** Dit à la page où en est la mise à jour : progress, ready, idle ou error. */
    private void updateState(String what, Object detail) {
        String arg = detail == null ? "null" : JSONObject.quote(String.valueOf(detail));
        runOnUiThread(() -> {
            if (!isDestroyed()) web.evaluateJavascript("window.updateState?.(\"" + what + "\"," + arg + ")", null);
        });
    }

    /** Dernière version publiée, demandée à GitHub au plus toutes les 6 heures. */
    private void checkUpdate(boolean now) {
        SharedPreferences p = prefs();
        long at = p.getLong("latestAt", 0);
        String known = p.getString("latest", null);
        if (!now && known != null && System.currentTimeMillis() - at < 6 * 3600_000L) {
            updateFound(known, false);
            return;
        }
        new Thread(() -> {
            try {
                String v = Update.latest();
                if (v != null) p.edit().putString("latest", v).putLong("latestAt", System.currentTimeMillis()).apply();
                updateFound(v, now);
            } catch (IOException e) {
                if (now) updateState("error", "Impossible de joindre GitHub : vérifie internet.");
                else if (known != null) updateFound(known, false);
            }
        }).start();
    }

    private void updateFound(String version, boolean asked) {
        String arg = version == null ? "null" : JSONObject.quote(version);
        runOnUiThread(() -> {
            if (!isDestroyed()) web.evaluateJavascript("window.updateFound?.(" + arg + "," + asked + ")", null);
        });
    }

    /** Télécharge la nouvelle version et la remet à Android, qui demande « Mettre à jour ? ». */
    private void update() {
        if (!getPackageManager().canRequestPackageInstalls()) {
            // Une seule fois : Android demande d'autoriser l'appli à installer des mises à jour.
            say("Autorise « Soundboard » à installer des applis, puis reviens ici.");
            updateAfterSettings = true;
            try {
                startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())));
            } catch (ActivityNotFoundException e) {
                updateAfterSettings = false;
                updateState("error", "Réglage introuvable : ouvre la page de la soundboard sur GitHub pour l'installer.");
            }
            return;
        }
        if (!updating.compareAndSet(false, true)) return;
        updateState("progress", 0);
        new Thread(() -> {
            try {
                File apk = Update.download(this, percent -> updateState("progress", percent));
                String wrong = Update.check(this, apk);
                if (wrong != null) {
                    Update.clean(this);
                    updating.set(false);
                    updateState("error", wrong);
                    return;
                }
                Update.install(this, apk);
            } catch (IOException | RuntimeException e) {
                Update.clean(this);
                updating.set(false);
                updateState("error", "Téléchargement raté (" + e.getMessage() + "). Réessaie.");
            }
        }).start();
    }

    /** Réponse d'Android après {@link Update#install}. */
    private void installed(Intent intent) {
        if (intent == null || !Update.DONE.equals(intent.getAction())) return;
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirm != null) {
                try {
                    startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                    updateState("ready", null);
                    return;
                } catch (ActivityNotFoundException ignored) {
                    // traité comme un échec ci-dessous
                }
            }
        }
        updating.set(false);
        Update.clean(this);
        if (status == PackageInstaller.STATUS_SUCCESS || status == PackageInstaller.STATUS_FAILURE_ABORTED) {
            updateState("idle", null);
        } else if (status == PackageInstaller.STATUS_FAILURE_CONFLICT || status == PackageInstaller.STATUS_FAILURE_INCOMPATIBLE) {
            updateState("error", "Android refuse : cette version n'est pas signée pareil. Désinstalle l'appli puis réinstalle-la.");
        } else if (status == PackageInstaller.STATUS_FAILURE_STORAGE) {
            updateState("error", "Plus assez de place sur le téléphone pour la mise à jour.");
        } else {
            updateState("error", "Android a refusé la mise à jour. Réessaie plus tard.");
        }
    }

    /** Menu « Partager » d'une autre appli : un lien, un son ou une vidéo. */
    private boolean receive(Intent intent) {
        if (intent == null || !Intent.ACTION_SEND.equals(intent.getAction())) return false;
        Shared s = new Shared();
        s.type = intent.getType() == null ? "" : intent.getType();
        Uri file = intent.getParcelableExtra(Intent.EXTRA_STREAM);
        if (file != null && (s.type.startsWith("audio/") || s.type.startsWith("video/"))) {
            s.file = file;
            s.name = displayName(file);
        } else {
            s.link = Web.firstLink(intent.getStringExtra(Intent.EXTRA_TEXT));
            if (s.link == null) {
                say("Rien à ajouter : partage un lien, un son ou une vidéo.");
                return false;
            }
            String subject = intent.getStringExtra(Intent.EXTRA_SUBJECT);
            s.name = subject == null || subject.trim().isEmpty() ? null : subject.trim();
        }
        shared = s;
        return true;
    }

    /** Le nom d'un fichier choisi ou partagé, sans son extension. */
    private String displayName(Uri file) {
        String name = null;
        try (Cursor c = getContentResolver().query(file, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (RuntimeException e) {
            // fournisseur qui ne dit pas le nom
        }
        if (name == null) return null;
        int dot = name.lastIndexOf('.');
        return (dot > 0 ? name.substring(0, dot) : name).replace('_', ' ').trim();
    }

    /** Retour : ferme le panneau ouvert dans la page, sinon range l'appli sans couper les sons. */
    @SuppressLint("GestureBackNavigation")
    @Override
    public void onBackPressed() {
        web.evaluateJavascript("goBack()", closed -> {
            if (!"true".equals(closed)) moveTaskToBack(true);
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != CHOOSE_FILE || chooser == null) return;
        Uri file = result == RESULT_OK && data != null ? data.getData() : null;
        if (file != null) chosen = file;
        chooser.onReceiveValue(file == null ? null : new Uri[] {file});
        chooser = null;
    }

    @Override
    protected void onDestroy() {
        web.destroy();
        super.onDestroy();
    }

    private SharedPreferences prefs() {
        return getSharedPreferences("soundboard", MODE_PRIVATE);
    }

    private void open() {
        fullScreen(false); // la page repart de zéro
        web.loadUrl("https://" + HOST + "/?app=" + BuildConfig.VERSION_NAME + (pc == null ? "" : "&t=" + pc.token));
    }

    private void say(String text) {
        Toast.makeText(this, text, Toast.LENGTH_LONG).show();
    }

    /** Suit un lien {@code soundboard://}, venu de la page ou du navigateur. */
    private void follow(Uri link) {
        if (link == null || !"soundboard".equals(link.getScheme()) || !link.isHierarchical()) return;
        if ("scan".equals(link.getHost())) scan();
        else if ("pair".equals(link.getHost())) pair(link.getQueryParameter("url"));
    }

    /** Le scanner de Google Play : il s'occupe de l'appareil photo, sans autorisation à donner. */
    private void scan() {
        GmsBarcodeScannerOptions options =
                new GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build();
        GmsBarcodeScanning.getClient(this, options).startScan()
                .addOnSuccessListener(this, code -> pair(code.getRawValue()))
                // Le téléphone le télécharge à la première utilisation.
                .addOnFailureListener(this, e -> say("Le scanner n'est pas encore prêt. Réessaie dans un instant, ou colle l'adresse."));
    }

    /** Relie l'appli au PC dont on a l'adresse, celle du QR code. */
    private void pair(String url) {
        Pc found = Pc.parse(url);
        if (found == null) {
            say("Ce n'est pas le QR code de la soundboard");
            return;
        }
        keep(found);
        open();
    }

    private void keep(Pc found) {
        pc = found;
        prefs().edit().putString("pc", found.link()).apply();
    }

    /** Le PC ne répond plus : il a peut-être changé d'adresse. */
    private void findPc() {
        Pc lost = pc;
        if (lost == null || !searching.compareAndSet(false, true)) return;
        new Thread(() -> {
            try {
                Pc found = lost.search(addresses());
                runOnUiThread(() -> {
                    // Relié à un autre PC entre-temps, ou appli fermée.
                    if (found == null || pc != lost || isDestroyed()) return;
                    keep(found);
                    web.evaluateJavascript("refresh()", null);
                });
            } catch (IOException | InterruptedException e) {
                // Pas de réseau : la page redemandera.
            } finally {
                searching.set(false);
            }
        }).start();
    }

    /** Les adresses du téléphone sur ses réseaux. */
    private static List<String> addresses() throws IOException {
        List<String> found = new ArrayList<>();
        for (NetworkInterface network : Collections.list(NetworkInterface.getNetworkInterfaces())) {
            for (InetAddress address : Collections.list(network.getInetAddresses())) {
                if (address instanceof Inet4Address) found.add(address.getHostAddress());
            }
        }
        return found;
    }

    /** Fond et barres d'Android aux couleurs de la page. */
    private void theme(boolean dark) {
        int bg = getColor(dark ? R.color.bg : R.color.bg_day);
        int bar = getColor(dark ? R.color.bar : R.color.bar_day);
        web.setBackgroundColor(bg);
        getWindow().setBackgroundDrawable(new ColorDrawable(bg));
        getWindow().setStatusBarColor(bg);
        getWindow().setNavigationBarColor(bar);
        View decor = getWindow().getDecorView();
        int light = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | (Build.VERSION.SDK_INT >= 27 ? View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR : 0);
        int now = decor.getSystemUiVisibility();
        decor.setSystemUiVisibility(dark ? now & ~light : now | light);
    }

    /** Cache les barres d'Android pendant un extrait. */
    private void fullScreen(boolean on) {
        View decor = getWindow().getDecorView();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController bars = decor.getWindowInsetsController();
            if (bars == null) return;
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            if (on) bars.hide(WindowInsets.Type.systemBars());
            else bars.show(WindowInsets.Type.systemBars());
        } else {
            int hidden = View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
            int now = decor.getSystemUiVisibility();
            decor.setSystemUiVisibility(on ? now | hidden : now & ~hidden);
        }
    }

    private static WebResourceResponse answer(int status, String reason, String type, InputStream body) {
        return new WebResourceResponse(type, "utf-8", status, reason, Collections.singletonMap("Cache-Control", "no-store"), body);
    }

    private static WebResourceResponse error(int status, String reason, String message) {
        return error(status, reason, message, "");
    }

    private static WebResourceResponse error(int status, String reason, String message, String code) {
        String json = "{\"error\":" + JSONObject.quote(message) + ",\"code\":" + JSONObject.quote(code) + "}";
        return answer(status, reason, "application/json", new ByteArrayInputStream(json.getBytes(StandardCharsets.UTF_8)));
    }

    private static WebResourceResponse json(Object value) {
        byte[] body = value.toString().getBytes(StandardCharsets.UTF_8);
        return answer(200, "OK", "application/json", new ByteArrayInputStream(body));
    }

    // ---------- Sons ajoutés sur ce téléphone ({@code /app/…}, jamais envoyés à Internet ni au PC tels quels) ----------

    private static final String NO_ROOM = "Plus de place sur le téléphone : libère un peu d'espace. Rien n'a été effacé.";

    /** Ce que la page demande à l'appli elle-même. */
    private WebResourceResponse local(Uri url) {
        String path = url.getPath() == null ? "" : url.getPath();
        try {
            switch (path) {
                case "/app/added":
                    return json(addedState());
                case "/app/search":
                    return json(search(url));
                case "/app/add":
                    return json(addFound(url));
                case "/app/add/file":
                    return json(addFile(chosen, url, null));
                case "/app/add/link":
                    return json(addLink(param(url, "url"), url));
                case "/app/add/shared": {
                    Shared s = shared;
                    if (s == null) throw new Web.Refused("Plus rien à ajouter : partage-le à nouveau.");
                    JSONObject r = s.file != null ? addFile(s.file, url, s.type) : addLink(s.link, url);
                    shared = null;
                    return json(r);
                }
                case "/app/shared":
                    return json(sharedState());
                case "/app/shared/clear":
                    shared = null;
                    return json(new JSONObject());
                case "/app/shared/file": {
                    Shared s = shared;
                    if (s == null || s.file == null || !s.type.startsWith("audio/")) return error(404, "Introuvable", "introuvable");
                    return answer(200, "OK", s.type, getContentResolver().openInputStream(s.file));
                }
                case "/app/file": {
                    Added.Entry e = added.find(param(url, "uid"));
                    if (e == null || e.isLink()) return error(404, "Introuvable", "Ce son n'est plus dans le téléphone");
                    return answer(200, "OK", "application/octet-stream", new FileInputStream(added.file(e)));
                }
                case "/app/edit": {
                    Added.Entry e = added.edit(param(url, "uid"), url.getQueryParameter("name"), url.getQueryParameter("emoji"), url.getQueryParameter("cat"));
                    // Déjà reçu par le PC et oublié ici : la page le change sur le PC.
                    if (e == null) throw new Web.Refused("Ce son n'est plus dans le téléphone", "gone");
                    sender.kick();
                    return json(e.json());
                }
                case "/app/remove": {
                    Added.Entry e = added.find(param(url, "uid"));
                    if (e != null && e.pc != null && !e.duplicate) {
                        try {
                            sender.remove(e);
                        } catch (IOException x) {
                            throw new Web.Refused("Il est déjà sur le PC, qui ne répond pas : supprime-le quand il sera allumé.");
                        }
                    }
                    if (e != null) added.forget(e.uid, false);
                    return json(addedState());
                }
                case "/app/forget":
                    added.forget(param(url, "uid"), true);
                    return json(new JSONObject());
                case "/app/retry":
                    added.retry(param(url, "uid"));
                    sender.kick();
                    return json(addedState());
                default:
                    return error(404, "Introuvable", "introuvable");
            }
        } catch (Web.Refused r) {
            return error(400, "Refus", r.getMessage(), r.code);
        } catch (Web.TooBig e) {
            return error(400, "Refus", "Ce fichier pèse plus de 50 Mo : trop lourd pour un son.", "big");
        } catch (IOException e) {
            if (getFilesDir().getUsableSpace() < 20L * 1024 * 1024) return error(400, "Refus", NO_ROOM, "room");
            return error(400, "Refus", "Le téléphone n'arrive pas à ranger ce son. Réessaie.");
        } catch (JSONException | RuntimeException e) {
            return error(400, "Refus", "Le téléphone n'arrive pas à faire ça. Réessaie.");
        }
    }

    private static String param(Uri url, String name) throws Web.Refused {
        String v = url.getQueryParameter(name);
        if (v == null || v.trim().isEmpty()) throw new Web.Refused("demande incomplète");
        return v.trim();
    }

    private JSONObject addedState() throws JSONException {
        return new JSONObject()
                .put("sounds", added.toJson())
                .put("sending", sender.sending == null ? JSONObject.NULL : sender.sending)
                .put("oldPc", sender.oldPc)
                .put("freesound", prefs().getString("freesound", null) != null);
    }

    private JSONObject sharedState() throws JSONException {
        Shared s = shared;
        if (s == null) return new JSONObject().put("kind", "none");
        return new JSONObject()
                .put("kind", s.file != null ? "file" : "link")
                .put("name", s.name == null ? JSONObject.NULL : s.name)
                .put("link", s.link == null ? JSONObject.NULL : s.link)
                .put("audio", s.file != null && s.type.startsWith("audio/"))
                .put("needsPc", s.link != null && Web.needsPc(s.link));
    }

    private JSONObject search(Uri url) throws Web.Refused, JSONException {
        String q = param(url, "q");
        int page = 1;
        try {
            page = Integer.parseInt(url.getQueryParameter("page"));
        } catch (NumberFormatException e) {
            // première page
        }
        List<Web.Found> found = "freesound".equals(url.getQueryParameter("src"))
                ? Web.searchFreesound(q, page, prefs().getString("freesound", null))
                : Web.searchMyInstants(q, page);
        JSONArray list = new JSONArray();
        for (Web.Found f : found) {
            JSONObject o = f.json();
            Added.Entry known = added.same(null, f.url);
            if (known != null) o.put("uid", known.uid);
            list.put(o);
        }
        return new JSONObject().put("results", list);
    }

    /** Place libre avant d'écrire : un son ne doit jamais remplir le téléphone. */
    private void room(long need) throws Web.Refused {
        if (getFilesDir().getUsableSpace() < need + 30L * 1024 * 1024) throw new Web.Refused(NO_ROOM, "room");
    }

    /** Un résultat de recherche : téléchargé ici, depuis le site du son. */
    private JSONObject addFound(Uri url) throws Web.Refused, IOException, JSONException {
        String from = param(url, "url");
        if (!Web.searchResult(from)) throw new Web.Refused("adresse de son non autorisée");
        Added.Entry known = added.same(null, from);
        if (known != null) return result(known, true);
        room(Web.MAX_BYTES);
        File part = added.part();
        try (OutputStream out = new FileOutputStream(part)) {
            Web.download(from, out);
        } catch (Web.Refused | IOException e) {
            part.delete();
            throw e;
        }
        return keep(part, from, url);
    }

    /** Un fichier du téléphone (son ou vidéo), choisi ou partagé. */
    private JSONObject addFile(Uri file, Uri url, String type) throws Web.Refused, IOException, JSONException {
        if (file == null) throw new Web.Refused("Choisis d'abord un fichier.");
        if (type == null) type = getContentResolver().getType(file);
        room(Web.MAX_BYTES);
        File part = added.part();
        try {
            if (type != null && type.startsWith("video/")) {
                Extract.audio(this, file, part);
            } else {
                try (InputStream in = getContentResolver().openInputStream(file); OutputStream out = new FileOutputStream(part)) {
                    if (in == null) throw new Web.Refused("Le téléphone n'arrive pas à lire ce fichier.");
                    Web.copy(in, out, Web.MAX_BYTES);
                } catch (SecurityException e) {
                    throw new Web.Refused("Le téléphone n'arrive pas à lire ce fichier.");
                }
            }
        } catch (Web.Refused | IOException e) {
            part.delete();
            throw e;
        }
        return keep(part, null, url);
    }

    /** Lien collé ou partagé : un fichier direct est pris ici, une vidéo attend le PC. */
    private JSONObject addLink(String link, Uri url) throws Web.Refused, IOException, JSONException {
        String l = link == null ? null : Web.firstLink(link);
        if (l == null) throw new Web.Refused("Colle un lien complet, qui commence par https://");
        if (Web.spotify(l)) throw new Web.Refused("Les liens Spotify s'ajoutent depuis le PC (Ajouter → Lien).");
        if (Web.needsPc(l)) {
            Added.Entry known = added.same(null, l);
            if (known != null) return result(known, true);
            Added.Entry e = added.add(null, null, l, name(url, "Son en attente du PC"), url.getQueryParameter("emoji"), url.getQueryParameter("cat"));
            sender.kick();
            return result(e, false).put("needsPc", true);
        }
        Added.Entry known = added.same(null, l);
        if (known != null) return result(known, true);
        room(Web.MAX_BYTES);
        File part = added.part();
        try (OutputStream out = new FileOutputStream(part)) {
            Web.download(l, out);
        } catch (Web.Refused | IOException e) {
            part.delete();
            throw e;
        }
        return keep(part, l, url);
    }

    private static String name(Uri url, String otherwise) {
        String n = url.getQueryParameter("name");
        return n == null || n.trim().isEmpty() ? otherwise : n.trim();
    }

    /** Vérifie le fichier reçu (format, durée) puis le range. */
    private JSONObject keep(File part, String from, Uri url) throws Web.Refused, IOException, JSONException {
        String ext;
        try (InputStream in = new FileInputStream(part)) {
            byte[] head = new byte[96];
            int n = 0;
            for (int r; n < head.length && (r = in.read(head, n, head.length - n)) > 0; ) n += r;
            ext = Web.sniff(head, n);
        }
        if (ext == null) {
            part.delete();
            throw new Web.Refused(from != null && from.startsWith("http")
                    ? "Ce lien ne mène pas à un son. Il faut un lien direct vers un .mp3, .wav… ou une vidéo YouTube, TikTok, Instagram, X."
                    : "Format non pris en charge : MP3, M4A, WAV, OGG ou FLAC, ou une vidéo.", "format");
        }
        long ms = Extract.duration(part);
        if (ms < 0) {
            part.delete();
            throw new Web.Refused("Ce téléphone n'arrive pas à lire ce son.", "format");
        }
        if (ms > Extract.MAX_MS) {
            part.delete();
            throw new Web.Refused("Ce son dure plus de 10 minutes : trop long.", "long");
        }
        long before = System.currentTimeMillis();
        Added.Entry e = added.add(part, ext, from, name(url, "Son"), url.getQueryParameter("emoji"), url.getQueryParameter("cat"));
        sender.kick();
        return result(e, e.added < before);
    }

    private static JSONObject result(Added.Entry e, boolean existed) throws JSONException {
        return new JSONObject().put("sound", e.json()).put("existed", existed);
    }

    /** Transmet une demande de la page au PC. */
    private WebResourceResponse forward(WebResourceRequest request) {
        Pc target = pc;
        Uri url = request.getUrl();
        // Android ne donne pas à l'appli ce que la page envoie : le fichier est relu ici.
        InputStream file = null;
        if ("/api/clip/upload".equals(url.getPath())) {
            try {
                file = getContentResolver().openInputStream(chosen);
            } catch (IOException | RuntimeException e) {
                // Fichier effacé, resté en ligne, ou accès repris par la galerie.
            }
            if (file == null) return error(400, "Refus", "Le téléphone n'arrive pas à lire ce fichier");
        }
        try (InputStream upload = file) {
            if (target == null) throw new IOException("aucun PC");
            HttpURLConnection c = target.send(request.getMethod(), url.getEncodedPath() + "?" + url.getEncodedQuery(), upload);
            int status = c.getResponseCode();
            // Une redirection ne vient pas de la soundboard (portail d'un Wi-Fi public…).
            if (status >= 300 && status < 400) throw new IOException("redirection");
            InputStream body = status < 400 ? c.getInputStream() : c.getErrorStream();
            if (body == null) body = new ByteArrayInputStream(new byte[0]);
            String type = c.getContentType();
            type = type == null ? "application/octet-stream" : type.split(";")[0].trim();
            return answer(status, status < 400 ? "OK" : "Refus", type, body);
        } catch (IOException e) {
            return error(504, "PC absent", "Le PC ne répond pas");
        }
    }

    /** Ce que la page demande à l'appli ({@code window.Appli}). */
    private class Bridge {
        @JavascriptInterface
        public void fullScreen(boolean on) {
            runOnUiThread(() -> MainActivity.this.fullScreen(on));
        }

        /** Nuit ou Jour, choisi dans la page : les barres d'Android suivent. */
        @JavascriptInterface
        public void theme(boolean dark) {
            prefs().edit().putBoolean("dark", dark).apply();
            runOnUiThread(() -> MainActivity.this.theme(dark));
        }

        @JavascriptInterface
        public void findPc() {
            MainActivity.this.findPc();
        }

        /** Le PC vient de répondre : la file d'attente part, la clé Freesound est relue. */
        @JavascriptInterface
        public void pcHere() {
            sender.kick();
            Pc target = pc;
            long now = System.currentTimeMillis();
            if (target == null || now - keyAsked < 10 * 60_000) return;
            keyAsked = now;
            new Thread(() -> {
                try {
                    String key = Sender.freesoundKey(target);
                    if (key == null) prefs().edit().remove("freesound").apply();
                    else prefs().edit().putString("freesound", key).apply();
                } catch (IOException e) {
                    keyAsked = 0; // PC trop vieux ou reparti : on redemandera
                }
            }).start();
        }

        /** Cherche une nouvelle version de l'appli (now : demandé par la personne). */
        @JavascriptInterface
        public void checkUpdate(boolean now) {
            runOnUiThread(() -> MainActivity.this.checkUpdate(now));
        }

        /** Bouton « Mettre à jour ». */
        @JavascriptInterface
        public void update() {
            runOnUiThread(MainActivity.this::update);
        }

        /** Son partagé depuis une autre appli et ajouté : retour à cette appli. */
        @JavascriptInterface
        public void done() {
            runOnUiThread(() -> moveTaskToBack(true));
        }
    }

    private class Files extends WebChromeClient {
        /** « Choisir une photo ou une vidéo » : la galerie d'Android, sans autorisation à donner. */
        @Override
        public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
            if (chooser != null) chooser.onReceiveValue(null);
            chooser = callback;
            // « Ajouter un son » demande un son ou une vidéo, « Galerie » une photo ou une vidéo.
            boolean sound = false;
            for (String type : params.getAcceptTypes()) sound |= type != null && type.startsWith("audio/");
            Intent pick = new Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_MIME_TYPES, sound ? new String[] {"audio/*", "video/*"} : new String[] {"image/*", "video/*"});
            try {
                startActivityForResult(pick, CHOOSE_FILE);
            } catch (ActivityNotFoundException e) {
                chooser = null;
                say("Aucune galerie sur ce téléphone");
                return false;
            }
            return true;
        }
    }

    private class Client extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (!HOST.equals(url.getHost())) return null; // miniatures de vidéos et GIF
            String path = url.getPath() == null ? "/" : url.getPath();
            if (path.startsWith("/api/")) return forward(request);
            if (path.startsWith("/app/")) return local(url);
            try {
                if (path.equals("/")) return answer(200, "OK", "text/html", getAssets().open("phone.html"));
                if (path.equals("/font.woff2")) return answer(200, "OK", "font/woff2", getAssets().open("SchibstedGrotesk-latin.woff2"));
                if (path.equals("/emoji.js")) return answer(200, "OK", "text/javascript", getAssets().open("emoji.js"));
            } catch (IOException e) {
                return error(500, "Erreur", "page absente de l'appli");
            }
            return error(404, "Introuvable", "introuvable");
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (HOST.equals(url.getHost())) return false;
            if ("https".equals(url.getScheme())) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, url)); // mise à jour de l'appli
                } catch (ActivityNotFoundException e) {
                    say("Aucun navigateur sur ce téléphone");
                }
            } else {
                follow(url);
            }
            return true;
        }

        /** Android a repris la mémoire de la page pendant que l'appli était cachée. */
        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            recreate();
            return true;
        }
    }
}
