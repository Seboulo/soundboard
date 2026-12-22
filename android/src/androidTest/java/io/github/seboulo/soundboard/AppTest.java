package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.SystemClock;
import android.util.Base64;
import android.view.WindowInsets;

import androidx.test.core.app.ActivityScenario;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/** Le parcours complet dans une vraie WebView, avec un faux PC. */
@RunWith(AndroidJUnit4.class)
public class AppTest {
    private static final String CODE = "0123456789abcdef0123456789abcdef";
    private static final String STATUS = "document.getElementById('status').textContent";

    @Test
    public void soundsAreCopiedThenPlayedWithoutThePc() throws Exception {
        Context context = ApplicationProvider.getApplicationContext();
        FakePc pc = new FakePc();
        Uri link = Uri.parse("soundboard://pair").buildUpon().appendQueryParameter("url", pc.link()).build();
        Intent pair = new Intent(Intent.ACTION_VIEW, link).setClass(context, MainActivity.class);
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(pair)) {
            waitFor(app, STATUS, "\"À jour\"");
            // L'image est copiée avec les sons, et l'emoji trouvé d'après le nom.
            waitFor(app, "document.querySelector('.pad img').naturalWidth", "2");
            assertEquals("\"🔔\"", js(app, "document.querySelectorAll('.pad .icon')[1].textContent"));
            play(app, "Bip");
            watch(app);

            // Une demande longue (récupérer une vidéo) ne bloque pas les autres.
            js(app, "window.order = ''; fetch('/api/slow').then(() => order += 'lent'); fetch('/api/state?t=" + CODE + "').then(() => order += 'vif ')");
            waitFor(app, "order", "\"vif lent\"");

            js(app, "document.querySelector('[data-where=pc]').click(); document.querySelector('.pad').click()");
            waitFor(app, "document.querySelectorAll('.pad').length", "2");
            SystemClock.sleep(1_000);
            assertEquals(1, pc.requests.stream().filter(r -> r.startsWith("POST /api/play?t=" + CODE + "&id=a")).count());
            js(app, "document.querySelector('[data-where=here]').click()");
        }

        pc.close();
        Intent start = new Intent(Intent.ACTION_MAIN).setClass(context, MainActivity.class);
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(start)) {
            waitFor(app, STATUS, "\"PC absent\"");
            assertEquals("true", js(app, "document.getElementById('offline').hidden"));
            play(app, "Bip");
            play(app, "Bell");
            waitFor(app, "document.querySelector('.pad img').naturalWidth", "2");
            watch(app);

            // Retour ferme le panneau, puis range l'appli.
            js(app, "document.getElementById('status').click()");
            assertEquals("false", js(app, "document.getElementById('pc-sheet').hidden"));
            app.onActivity(MainActivity::onBackPressed);
            waitFor(app, "document.getElementById('pc-sheet').hidden", "true");
        }
    }

    /** Appuie sur un pad : il s'allume, puis s'éteint à la fin du son, sans erreur. */
    private static void play(ActivityScenario<MainActivity> app, String name) throws Exception {
        js(app, "[...document.querySelectorAll('.pad')].find((p) => p.textContent.includes('" + name + "')).click()");
        waitFor(app, "local.size === 1 && !![...local.values()][0].audio && [...local.values()][0].audio.currentTime > 0", "true");
        waitFor(app, "local.size", "0");
        assertEquals("true", js(app, "document.getElementById('error').hidden"));
    }

    /** Ouvre l'extrait en plein écran : sa vignette est là, il avance, puis se ferme tout seul à la fin. */
    private static void watch(ActivityScenario<MainActivity> app) throws Exception {
        js(app, "[...document.querySelectorAll('.tab')].find((t) => t.textContent === 'Extraits').click()");
        waitFor(app, "document.querySelector('.tile img').naturalWidth", "2");
        js(app, "document.querySelector('.tile').click()");
        waitFor(app, "video.currentTime > 0 && video.videoWidth", "320");
        waitForBars(app, false);
        assertEquals("\"Bravo\"", js(app, "document.getElementById('video-text').textContent"));
        waitFor(app, "document.getElementById('player').hidden", "true");
        waitForBars(app, true);
        assertEquals("true", js(app, "document.getElementById('error').hidden"));
        js(app, "document.querySelector('.tab').click()");
    }

    /** Provisoire : ouvre et rejoue plusieurs fois, et note l'état quand un son ne part pas. */
    @Test
    public void diag() throws Exception {
        Context context = ApplicationProvider.getApplicationContext();
        FakePc pc = new FakePc();
        Uri link = Uri.parse("soundboard://pair").buildUpon().appendQueryParameter("url", pc.link()).build();
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(new Intent(Intent.ACTION_VIEW, link).setClass(context, MainActivity.class))) {
            waitFor(app, STATUS, "\"À jour\"");
        }
        pc.close();
        int bad = 0;
        for (int i = 0; i < 14; i++) {
            try (ActivityScenario<MainActivity> app = ActivityScenario.launch(new Intent(Intent.ACTION_MAIN).setClass(context, MainActivity.class))) {
                waitFor(app, "document.querySelectorAll('.pad').length", "2");
                if (i % 2 == 1) waitFor(app, STATUS, "\"PC absent\"");
                for (int k = 0; k < 2; k++) {
                    js(app, "window.trace = []; ['play','playing','pause','waiting','stalled','error','ended'].forEach((e) => 0); document.querySelectorAll('.pad')[" + k + "].click()");
                    StringBuilder log = new StringBuilder();
                    boolean ok = false;
                    for (int t = 0; t < 30 && !ok; t++) {
                        SystemClock.sleep(100);
                        String s = js(app, "(() => { const p = [...local.values()][0]; const a = p && p.audio; return [local.size, ctx && ctx.state, ctx && ctx.currentTime.toFixed(2), a && a.currentTime.toFixed(2), a && a.paused, a && a.readyState, a && a.error && a.error.message, document.hidden, document.getElementById('error').hidden ? '' : document.getElementById('error').textContent].join(' ') })()");
                        ok = "true".equals(js(app, "local.size === 1 && !![...local.values()][0].audio && [...local.values()][0].audio.currentTime > 0"));
                        if (t % 5 == 0 || ok) log.append(t).append(": ").append(s).append(" | ");
                    }
                    if (!ok) bad++;
                    android.util.Log.i("DIAG", "tour " + i + " pad " + k + (ok ? " ok " : " RATE ") + log);
                    for (int t = 0; t < 60 && !"0".equals(js(app, "local.size")); t++) SystemClock.sleep(100);
                    android.util.Log.i("DIAG", "tour " + i + " pad " + k + " fin " + js(app, "local.size"));
                    js(app, "stopAllLocal()");
                }
                if (i % 3 == 0) watch(app);
            }
        }
        android.util.Log.i("DIAG", "rates " + bad);
    }

    private static void waitForBars(ActivityScenario<MainActivity> app, boolean expected) {
        AtomicReference<Boolean> seen = new AtomicReference<>();
        for (long end = SystemClock.uptimeMillis() + 10_000; SystemClock.uptimeMillis() < end; SystemClock.sleep(50)) {
            app.onActivity(a -> seen.set(a.web.getRootWindowInsets().isVisible(WindowInsets.Type.statusBars())));
            if (seen.get() == expected) return;
        }
        assertEquals("barres d'Android", expected, seen.get());
    }

    private static void waitFor(ActivityScenario<MainActivity> app, String script, String expected) throws Exception {
        String seen = null;
        for (long end = SystemClock.uptimeMillis() + 30_000; SystemClock.uptimeMillis() < end; SystemClock.sleep(50)) {
            seen = js(app, script);
            if (expected.equals(seen)) return;
        }
        assertEquals(script, expected, seen);
    }

    private static String js(ActivityScenario<MainActivity> app, String script) throws Exception {
        AtomicReference<String> result = new AtomicReference<>();
        CountDownLatch done = new CountDownLatch(1);
        app.onActivity(a -> a.web.evaluateJavascript(script, value -> {
            result.set(value);
            done.countDown();
        }));
        assertTrue(script, done.await(20, TimeUnit.SECONDS));
        return result.get();
    }

    private static class FakePc {
        final List<String> requests = new CopyOnWriteArrayList<>();
        private final ServerSocket server = new ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"));

        FakePc() throws IOException {
            new Thread(() -> {
                while (!server.isClosed()) {
                    try {
                        Socket s = server.accept();
                        new Thread(() -> answer(s)).start();
                    } catch (IOException e) {
                        return;
                    }
                }
            }).start();
        }

        String link() {
            return "http://127.0.0.1:" + server.getLocalPort() + "/?t=" + CODE;
        }

        void close() throws IOException {
            server.close();
        }

        private void answer(Socket socket) {
            try (Socket s = socket) {
                BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
                String request = in.readLine();
                if (request == null) return;
                for (String line = in.readLine(); line != null && !line.isEmpty(); ) line = in.readLine();
                requests.add(request);
                String type = "application/json";
                byte[] body = "{\"ok\":true}".getBytes(StandardCharsets.UTF_8);
                if (request.contains("/api/slow")) SystemClock.sleep(4_000);
                if (request.contains("/api/state")) body = STATE.getBytes(StandardCharsets.UTF_8);
                if (request.contains("/api/image") || request.contains("/api/clip/image")) {
                    type = "application/octet-stream";
                    body = Base64.decode(PNG, Base64.DEFAULT);
                }
                if (request.contains("/api/sound")) {
                    type = "application/octet-stream";
                    body = wav();
                }
                if (request.contains("/api/clip?")) {
                    type = "application/octet-stream";
                    body = clip();
                }
                OutputStream out = s.getOutputStream();
                out.write(("HTTP/1.1 200 OK\r\nContent-Type: " + type + "\r\nContent-Length: " + body.length
                        + "\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.UTF_8));
                out.write(body);
                out.flush();
            } catch (IOException e) {
                // La page est partie : rien à répondre.
            }
        }

        private static final String STATE = "{\"sounds\":["
                + "{\"id\":\"a\",\"name\":\"Bip\",\"color\":\"#4f46e5\",\"favorite\":true,\"img\":\"x\",\"v\":\"1\",\"gain\":0.5,\"loop\":false,\"keep\":false},"
                + "{\"id\":\"b\",\"name\":\"Bell\",\"color\":\"#16a34a\",\"favorite\":false,\"v\":\"1\",\"gain\":0.5,\"loop\":false,\"keep\":false}"
                + "],\"clips\":[{\"id\":\"c\",\"v\":\"1\",\"title\":\"Bravo\",\"style\":\"\",\"kept\":true,\"from\":null}"
                + "],\"playing\":[],\"in_room\":false,\"stop_previous\":true,\"room\":{\"members\":[],\"target\":null}}";

        /** Une image de 2 × 2 pixels. */
        private static final String PNG = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGP476AARAwQCgAp7gV9rRjazwAAAABJRU5ErkJggg==";

        /** Trois secondes de vidéo H.264 et AAC, faites avec les réglages du PC (`phone_args`). */
        private static byte[] clip() throws IOException {
            try (InputStream in = InstrumentationRegistry.getInstrumentation().getContext().getAssets().open("clip.mp4")) {
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] part = new byte[8_192];
                for (int n = in.read(part); n > 0; n = in.read(part)) out.write(part, 0, n);
                return out.toByteArray();
            }
        }

        /** Trois secondes de son, mono 8 kHz 16 bits : le temps de le voir jouer sur un émulateur lent. */
        private static byte[] wav() {
            int rate = 8_000;
            int samples = 3 * rate;
            ByteBuffer b = ByteBuffer.allocate(44 + samples * 2).order(ByteOrder.LITTLE_ENDIAN);
            b.put("RIFF".getBytes(StandardCharsets.US_ASCII)).putInt(36 + samples * 2);
            b.put("WAVEfmt ".getBytes(StandardCharsets.US_ASCII)).putInt(16).putShort((short) 1).putShort((short) 1);
            b.putInt(rate).putInt(rate * 2).putShort((short) 2).putShort((short) 16);
            b.put("data".getBytes(StandardCharsets.US_ASCII)).putInt(samples * 2);
            for (int i = 0; i < samples; i++) b.putShort((short) (Math.sin(i * 0.3) * 8_000));
            return b.array();
        }
    }
}
