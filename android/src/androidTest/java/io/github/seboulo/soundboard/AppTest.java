package io.github.seboulo.soundboard;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.SystemClock;
import android.provider.MediaStore;
import android.util.Base64;
import android.view.MotionEvent;
import android.view.WindowInsets;

import androidx.test.core.app.ActivityScenario;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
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
            // La police est bien rangée dans l'appli.
            waitFor(app, "[...document.fonts].some((f) => f.status === 'loaded')", "true");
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
            sendFromGallery(app, pc, "mp4", FakePc.clip());
            sendFromGallery(app, pc, "png", Base64.decode(FakePc.PNG, Base64.DEFAULT));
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

        // La box a donné une autre adresse au PC : l'appli le retrouve et s'en souvient.
        FakePc moved = new FakePc("127.0.0.2", pc.server.getLocalPort());
        for (int i = 0; i < 2; i++) {
            try (ActivityScenario<MainActivity> app = ActivityScenario.launch(start)) {
                waitFor(app, STATUS, "\"À jour\"");
            }
        }
        assertEquals(1, moved.requests.stream().filter(r -> r.startsWith("GET /api/hello?")).count());
        moved.close();
    }


    /**
     * Un son ajouté sur le téléphone, PC éteint : il se joue tout de suite, puis
     * part au PC quand il revient, entier et une seule fois. Même chose depuis
     * le menu « Partager » d'une autre appli.
     */
    @Test
    public void soundsAddedOnThePhoneReachThePcLater() throws Exception {
        Context context = ApplicationProvider.getApplicationContext();
        FakePc pc = new FakePc();
        int port = pc.server.getLocalPort();
        Uri link = Uri.parse("soundboard://pair").buildUpon().appendQueryParameter("url", pc.link()).build();
        Intent pair = new Intent(Intent.ACTION_VIEW, link).setClass(context, MainActivity.class);
        byte[] sound = FakePc.wav();
        byte[] other = FakePc.wav();
        other[200] ^= 1;
        Uri file = audioFile(context, "coin_coin.wav", sound);
        File kept = new File(context.getFilesDir(), "added");
        forget(kept);
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(pair)) {
            waitFor(app, STATUS, "\"À jour\"");
            pc.close();
            waitFor(app, "/absent/.test(" + STATUS + ")", "true");

            // « + », Fichier, le son choisi : il est là, marqué « en attente du PC ».
            Instrumentation android = InstrumentationRegistry.getInstrumentation();
            Instrumentation.ActivityMonitor choice = new Instrumentation.ActivityMonitor() {
                @Override
                public Instrumentation.ActivityResult onStartActivity(Intent intent) {
                    if (!Intent.ACTION_GET_CONTENT.equals(intent.getAction())) return null;
                    String[] types = intent.getStringArrayExtra(Intent.EXTRA_MIME_TYPES);
                    assertEquals("audio/*", types[0]);
                    return new Instrumentation.ActivityResult(Activity.RESULT_OK, new Intent().setData(file));
                }
            };
            android.addMonitor(choice);
            try {
                js(app, "document.getElementById('add-open').click(); document.querySelector('[data-add=file]').click()");
                touch(app, "[data-pane-add=file] label");
                waitFor(app, "document.querySelectorAll('.pad .later').length", "1");
            } finally {
                android.removeMonitor(choice);
            }
            assertEquals("\"⏳ PC\"", js(app, "document.querySelector('.pad .later').textContent"));
            js(app, "document.getElementById('add-close').click()");
            play(app, "coin coin");

            // Le PC revient : le son part, entier, une seule fois.
            FakePc back = new FakePc("127.0.0.1", port);
            waitFor(app, "document.querySelectorAll('.pad .later').length", "0");
            assertEquals(1, back.sounds.size());
            assertArrayEquals(sound, back.sounds.get(0));
            assertEquals(1, back.requests.stream().filter(r -> r.startsWith("POST /api/sound/add?t=" + CODE + "&uid=") && r.contains("&name=coin%20coin&") && r.contains("&ext=wav ")).count());
            SystemClock.sleep(3_000);
            assertEquals(1, back.sounds.size());

            // Menu « Partager » d'une autre appli : petite fiche, puis ajout.
            Intent share = new Intent(Intent.ACTION_SEND).setClass(context, MainActivity.class).setType("audio/wav")
                    .putExtra(Intent.EXTRA_STREAM, audioFile(context, "rire.wav", other))
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            app.onActivity(a -> a.startActivity(share));
            waitFor(app, "document.getElementById('share-sheet').hidden", "false");
            assertEquals("\"rire\"", js(app, "document.getElementById('share-name').value"));
            js(app, "document.getElementById('share-ok').click()");
            for (long end = SystemClock.uptimeMillis() + 20_000; back.sounds.size() < 2 && SystemClock.uptimeMillis() < end; ) SystemClock.sleep(100);
            assertEquals(2, back.sounds.size());
            assertArrayEquals(other, back.sounds.get(1));
            back.close();
        } finally {
            forget(kept); // l'autre essai part d'un téléphone sans son ajouté
        }
    }

    private static void forget(File dir) {
        File[] files = dir.listFiles();
        for (File f : files == null ? new File[0] : files) f.delete();
    }

    /** Un son rangé dans la musique du téléphone. */
    private static Uri audioFile(Context context, String name, byte[] data) throws IOException {
        ContentValues values = new ContentValues();
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
        values.put(MediaStore.MediaColumns.MIME_TYPE, "audio/wav");
        Uri file = context.getContentResolver().insert(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, values);
        try (OutputStream out = context.getContentResolver().openOutputStream(file)) {
            out.write(data);
        }
        return file;
    }

    /** « Galerie » : une vidéo ou une photo du téléphone arrive entière au PC, puis part chez un pote. */
    private static void sendFromGallery(ActivityScenario<MainActivity> app, FakePc pc, String ext, byte[] data) throws Exception {
        boolean photo = ext.equals("png");
        Instrumentation android = InstrumentationRegistry.getInstrumentation();
        ContentValues values = new ContentValues();
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, "soundboard-essai." + ext);
        values.put(MediaStore.MediaColumns.MIME_TYPE, photo ? "image/png" : "video/mp4");
        Uri gallery = photo ? MediaStore.Images.Media.EXTERNAL_CONTENT_URI : MediaStore.Video.Media.EXTERNAL_CONTENT_URI;
        Uri file = android.getTargetContext().getContentResolver().insert(gallery, values);
        try (OutputStream out = android.getTargetContext().getContentResolver().openOutputStream(file)) {
            out.write(data);
        }
        // À la place de la galerie : ce choix, tout de suite.
        Instrumentation.ActivityMonitor choice = new Instrumentation.ActivityMonitor() {
            @Override
            public Instrumentation.ActivityResult onStartActivity(Intent intent) {
                if (!Intent.ACTION_GET_CONTENT.equals(intent.getAction())) return null;
                return new Instrumentation.ActivityResult(Activity.RESULT_OK, new Intent().setData(file));
            }
        };
        android.addMonitor(choice);
        try {
            js(app, "document.getElementById('clip').click(); document.querySelector('[data-src=file]').click()");
            touch(app, "[data-pane=file] label");
            waitFor(app, "document.getElementById('csend').disabled", "false");
            // La photo choisie se voit avant de partir.
            if (photo) waitFor(app, "document.getElementById('ready-img').naturalWidth", "2");
        } finally {
            android.removeMonitor(choice);
            android.getTargetContext().getContentResolver().delete(file, null, null);
        }
        assertArrayEquals(data, pc.uploaded);
        assertEquals(1, pc.requests.stream().filter(r -> r.startsWith("POST /api/clip/upload?t=" + CODE + "&ext=" + ext + " ")).count());
        // La vidéo se montre, et son passage se choisit sur la barre de temps.
        if (!photo) waitFor(app, "document.getElementById('passage').hidden", "false");
        js(app, "document.getElementById('csend').click()");
        waitFor(app, "document.getElementById('sheet').hidden", "true");
        assertEquals(1, pc.requests.stream().filter(r -> r.startsWith("POST /api/clip/send?t=" + CODE + "&media=telephone." + ext + "&") && (photo || r.contains("&end="))).count());
        assertEquals("true", js(app, "document.getElementById('error').hidden"));
    }

    /** Un vrai doigt : la page n'a le droit d'ouvrir la galerie que comme ça. */
    private static void touch(ActivityScenario<MainActivity> app, String selector) throws Exception {
        // Une fiche monte en 0,2 s : touchée pendant qu'elle bouge, le doigt peut
        // tomber à côté du bouton. On attend qu'elle soit posée.
        waitFor(app, "(() => { for (let e = document.querySelector('" + selector + "'); e; e = e.parentElement)"
                + " if (e.getAnimations().some((a) => a.playState === 'running')) return false; return true; })()", "true");
        String at = js(app, "(() => { const r = document.querySelector('" + selector + "').getBoundingClientRect();"
                + "return (r.x + r.width / 2) * devicePixelRatio + ' ' + (r.y + r.height / 2) * devicePixelRatio; })()");
        String[] xy = at.replace("\"", "").split(" ");
        long start = SystemClock.uptimeMillis();
        for (int action : new int[] {MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
            app.onActivity(a -> {
                MotionEvent e = MotionEvent.obtain(start, SystemClock.uptimeMillis(), action, Float.parseFloat(xy[0]), Float.parseFloat(xy[1]), 0);
                a.web.dispatchTouchEvent(e);
                e.recycle();
            });
            SystemClock.sleep(60);
        }
    }

    /**
     * Note dans la page jusqu'où chaque son et chaque vidéo a joué. L'émulateur
     * met parfois trois secondes à répondre : demandée pendant la lecture, la
     * réponse arrivait une fois le son fini.
     */
    private static void listen(ActivityScenario<MainActivity> app) throws Exception {
        js(app, "window.heard = 0; if (!window.listening) { window.listening = true;"
                + "const note = (media) => media.addEventListener('ended', () => heard = media.currentTime, true);"
                + "const Real = Audio; window.Audio = function (src) { const a = new Real(src); note(a); return a; };"
                + "document.addEventListener('ended', (e) => heard = e.target.currentTime, true); }");
    }

    /** Appuie sur un pad : le son joue jusqu'au bout, puis le pad s'éteint, sans erreur. */
    private static void play(ActivityScenario<MainActivity> app, String name) throws Exception {
        listen(app);
        js(app, "[...document.querySelectorAll('.pad')].find((p) => p.textContent.includes('" + name + "')).click()");
        waitFor(app, "heard > 2.9 && local.size === 0", "true");
        assertEquals("true", js(app, "document.getElementById('error').hidden"));
    }

    /** Ouvre l'extrait en plein écran : sa vignette est là, il joue, puis se ferme tout seul à la fin. */
    private static void watch(ActivityScenario<MainActivity> app) throws Exception {
        listen(app);
        js(app, "[...document.querySelectorAll('.tab')].find((t) => t.textContent === 'Extraits').click()");
        waitFor(app, "document.querySelector('.tile img').naturalWidth", "2");
        // En pause dès qu'il démarre, le temps de regarder l'écran.
        js(app, "video.addEventListener('playing', () => video.pause(), { once: true }); document.querySelector('.tile').click()");
        waitFor(app, "video.videoWidth", "320");
        waitFor(app, "video.paused && !document.getElementById('player').hidden", "true");
        waitForBars(app, false);
        assertEquals("\"Bravo\"", js(app, "document.getElementById('video-text').textContent"));
        js(app, "video.play()");
        waitFor(app, "heard > 2.9 && document.getElementById('player').hidden", "true");
        waitForBars(app, true);
        assertEquals("true", js(app, "document.getElementById('error').hidden"));
        js(app, "document.querySelector('.tab').click()");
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
        volatile byte[] uploaded;
        /** Sons ajoutés sur le téléphone et reçus ici. */
        final List<byte[]> sounds = new CopyOnWriteArrayList<>();
        private final ServerSocket server;

        FakePc() throws IOException {
            this("127.0.0.1", 0);
        }

        FakePc(String address, int port) throws IOException {
            server = new ServerSocket(port, 50, InetAddress.getByName(address));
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
                InputStream in = new BufferedInputStream(s.getInputStream());
                String request = line(in);
                if (request.isEmpty()) return;
                int length = 0;
                for (String h = line(in); !h.isEmpty(); h = line(in)) {
                    if (h.toLowerCase(java.util.Locale.ROOT).startsWith("content-length:")) length = Integer.parseInt(h.substring(15).trim());
                }
                if (request.contains("/api/clip/upload")) uploaded = chunks(in);
                if (request.contains("/api/sound/add")) {
                    byte[] got = new byte[length];
                    for (int n = 0; n < length; n++) got[n] = (byte) in.read();
                    sounds.add(got);
                }
                requests.add(request);
                String type = "application/json";
                byte[] body = "{\"ok\":true}".getBytes(StandardCharsets.UTF_8);
                if (request.contains("/api/sound/add")) body = ("{\"id\":\"n" + sounds.size() + "\"}").getBytes(StandardCharsets.UTF_8);
                if (request.contains("/api/clip/upload")) {
                    String file = request.contains("ext=png") ? "telephone.png\",\"kind\":\"image" : "telephone.mp4\",\"kind\":\"video";
                    body = ("{\"path\":\"" + file + "\"}").getBytes(StandardCharsets.UTF_8);
                }
                if (request.contains("/api/hello")) {
                    type = "text/plain";
                    body = Pc.proof(CODE, request.split("[= ]")[2]).getBytes(StandardCharsets.UTF_8);
                }
                if (request.contains("/api/slow")) SystemClock.sleep(4_000);
                if (request.contains("/api/state")) body = STATE.getBytes(StandardCharsets.UTF_8);
                if (request.contains("/api/image") || request.contains("/api/clip/image")) {
                    type = "application/octet-stream";
                    body = Base64.decode(PNG, Base64.DEFAULT);
                }
                if (request.contains("/api/sound?")) {
                    type = "application/octet-stream";
                    body = wav();
                }
                if (request.contains("/api/clip?") || request.contains("/api/clip/media?")) {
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

        private static String line(InputStream in) throws IOException {
            StringBuilder line = new StringBuilder();
            for (int c = in.read(); c >= 0 && c != '\n'; c = in.read()) if (c != '\r') line.append((char) c);
            return line.toString();
        }

        /** Un envoi dont la taille n'est pas annoncée : des morceaux, chacun précédé de la sienne. */
        private static byte[] chunks(InputStream in) throws IOException {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            for (int n = Integer.parseInt(line(in), 16); n > 0; n = Integer.parseInt(line(in), 16)) {
                for (int i = 0; i < n; i++) out.write(in.read());
                line(in);
            }
            line(in);
            return out.toByteArray();
        }

        private static final String STATE = "{\"sounds\":["
                + "{\"id\":\"a\",\"name\":\"Bip\",\"color\":\"#4f46e5\",\"favorite\":true,\"img\":\"x\",\"v\":\"1\",\"gain\":0.5,\"loop\":false,\"keep\":false},"
                + "{\"id\":\"b\",\"name\":\"Bell\",\"color\":\"#16a34a\",\"favorite\":false,\"v\":\"1\",\"gain\":0.5,\"loop\":false,\"keep\":false}"
                + "],\"clips\":[{\"id\":\"c\",\"v\":\"1\",\"title\":\"Bravo\",\"style\":\"\",\"kept\":true,\"from\":null}"
                + "],\"playing\":[],\"in_room\":true,\"stop_previous\":true,\"room\":{\"members\":[{\"id\":\"z\",\"name\":\"Kev\"}],\"target\":null}}";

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
