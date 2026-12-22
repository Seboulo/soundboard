package io.github.seboulo.soundboard;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.media.AudioManager;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.nio.charset.StandardCharsets;
import java.util.Collections;

/**
 * La page du téléphone (ui/phone.html), rangée dans l'appli pour s'ouvrir même
 * sans le PC. La page garde elle-même les copies des sons ; l'appli ne fait que
 * transmettre ses demandes {@code /api/…} au PC.
 */
public class MainActivity extends Activity {
    /** Domaine réservé par Google à cet usage : il ne mène nulle part sur Internet. */
    static final String HOST = "appassets.androidplatform.net";

    WebView web;
    private volatile Pc pc;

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
        setContentView(web);
        pc = Pc.parse(prefs().getString("pc", null));
        // Activité recréée (thème changé) : le lien a déjà été lu.
        if (saved == null) pair(getIntent().getData());
        open();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (pair(intent.getData())) open();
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
        web.loadUrl("https://" + HOST + "/" + (pc == null ? "" : "?t=" + pc.token));
    }

    /** Relie l'appli au PC d'un lien {@code soundboard://pair?url=…}. */
    private boolean pair(Uri link) {
        if (link == null || !"soundboard".equals(link.getScheme()) || !link.isHierarchical()) return false;
        Pc found = Pc.parse(link.getQueryParameter("url"));
        if (found == null) {
            Toast.makeText(this, "Ce lien ne mène pas à une soundboard", Toast.LENGTH_LONG).show();
            return false;
        }
        pc = found;
        prefs().edit().putString("pc", found.link()).apply();
        Toast.makeText(this, "Appli reliée à ton PC", Toast.LENGTH_SHORT).show();
        return true;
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
        try {
            if (target == null) throw new IOException("aucun PC");
            HttpURLConnection c = target.send(request.getMethod(), url.getEncodedPath() + "?" + url.getEncodedQuery());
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

    private class Client extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (!HOST.equals(url.getHost())) return null; // miniatures de vidéos et GIF
            String path = url.getPath() == null ? "/" : url.getPath();
            if (path.startsWith("/api/")) return forward(request);
            if (!path.equals("/")) return error(404, "Introuvable", "introuvable");
            try {
                return answer(200, "OK", "text/html", getAssets().open("phone.html"));
            } catch (IOException e) {
                return error(500, "Erreur", "page absente de l'appli");
            }
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            if (HOST.equals(request.getUrl().getHost())) return false;
            if (pair(request.getUrl())) open(); // adresse collée dans l'appli
            return true;
        }
    }
}
