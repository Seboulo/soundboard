package io.github.seboulo.soundboard;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.media.AudioManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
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

import java.io.ByteArrayInputStream;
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

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
        web = new WebView(this);
        web.setBackgroundColor(getColor(R.color.bg));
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
        pc = Pc.parse(prefs().getString("pc", null));
        // Activité recréée (thème changé) ou rouverte depuis les applis récentes :
        // le lien a déjà été suivi, et relierait à une ancienne adresse.
        boolean again = (getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (saved == null && !again) follow(getIntent().getData());
        open();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        follow(intent.getData());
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
        String json = "{\"error\":\"" + message + "\"}";
        return answer(status, reason, "application/json", new ByteArrayInputStream(json.getBytes(StandardCharsets.UTF_8)));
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

        @JavascriptInterface
        public void findPc() {
            MainActivity.this.findPc();
        }
    }

    private class Files extends WebChromeClient {
        /** « Choisir une photo ou une vidéo » : la galerie d'Android, sans autorisation à donner. */
        @Override
        public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
            if (chooser != null) chooser.onReceiveValue(null);
            chooser = callback;
            Intent pick = new Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"image/*", "video/*"});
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
            try {
                if (path.equals("/")) return answer(200, "OK", "text/html", getAssets().open("phone.html"));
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
