package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.Function;

/** La file d'attente, avec un faux PC qui coupe, refuse ou répond. */
public class SenderTest {
    private static final String CODE = "0123456789abcdef0123456789abcdef";

    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    /** Réponse du faux PC : {@code null} coupe la connexion sans répondre. */
    private static final class FakePc implements AutoCloseable {
        final ServerSocket socket;
        final List<String> requests = new CopyOnWriteArrayList<>();
        final List<Integer> bodies = new CopyOnWriteArrayList<>();
        volatile Function<String, String> answer;

        FakePc(Function<String, String> answer) throws IOException {
            this.answer = answer;
            socket = new ServerSocket(0, 50, InetAddress.getLoopbackAddress());
            Thread t = new Thread(() -> {
                while (!socket.isClosed()) {
                    try (Socket s = socket.accept()) {
                        serve(s);
                    } catch (IOException e) {
                        // connexion coupée exprès
                    }
                }
            });
            t.setDaemon(true);
            t.start();
        }

        private void serve(Socket s) throws IOException {
            InputStream in = s.getInputStream();
            StringBuilder head = new StringBuilder();
            while (!head.toString().endsWith("\r\n\r\n")) {
                int c = in.read();
                if (c < 0) return;
                head.append((char) c);
            }
            String line = head.substring(0, head.indexOf("\r\n"));
            requests.add(line);
            int length = 0;
            for (String h : head.toString().split("\r\n")) {
                if (h.toLowerCase().startsWith("content-length:")) length = Integer.parseInt(h.substring(15).trim());
            }
            String reply = answer.apply(line);
            if (reply == null) return; // coupure : rien lu, rien répondu
            byte[] body = new byte[length];
            for (int n = 0; n < length; ) n += Math.max(0, in.read(body, n, length - n));
            bodies.add(length);
            String[] parts = reply.split(" ", 2);
            byte[] json = parts[1].getBytes(StandardCharsets.UTF_8);
            OutputStream out = s.getOutputStream();
            out.write(("HTTP/1.1 " + parts[0] + " X\r\nContent-Type: application/json\r\nContent-Length: " + json.length
                    + "\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.UTF_8));
            out.write(json);
            out.flush();
        }

        Pc pc() {
            return Pc.parse("http://127.0.0.1:" + socket.getLocalPort() + "/?t=" + CODE);
        }

        @Override
        public void close() throws IOException {
            socket.close();
        }
    }

    private Added added() throws IOException {
        return new Added(tmp.newFolder());
    }

    private static File sound(Added added, String text) throws IOException {
        File f = added.part();
        Files.write(f.toPath(), text.getBytes(StandardCharsets.UTF_8));
        return f;
    }

    private static Sender sender(Added added, Pc pc) {
        return new Sender(added, new Sender.Target() {
            @Override
            public Pc pc() {
                return pc;
            }

            @Override
            public void changed() {}
        });
    }

    @Test
    public void resumesAfterACutAndNeverDoubles() throws Exception {
        Added added = added();
        Added.Entry a = added.add(sound(added, "le son A"), "mp3", null, "Coin coin", "🦆", "Memes");
        Added.Entry b = added.add(sound(added, "le son B"), "wav", null, "Bip", null, null);
        int[] calls = {0};
        try (FakePc pc = new FakePc(line -> ++calls[0] == 1 ? null : "200 {\"id\":\"pc-" + calls[0] + "\"}")) {
            Sender sender = sender(added, pc.pc());
            // Coupure au premier envoi : la tournée s'arrête, rien n'est perdu.
            sender.round();
            assertEquals(2, added.waiting());
            sender.round();
            assertEquals(0, added.waiting());
            assertEquals("pc-2", added.find(a.uid).pc);
            assertEquals("pc-3", added.find(b.uid).pc);
            // Toute la taille annoncée : le PC repère un envoi coupé.
            assertEquals(List.of(8, 8), pc.bodies);
            String first = pc.requests.get(1);
            assertTrue(first, first.startsWith("POST /api/sound/add?t=" + CODE + "&uid=" + a.uid + "&name=Coin%20coin&emoji=%F0%9F%A6%86&cat=Memes&ext=mp3 "));
            // Plus rien à envoyer : une autre tournée ne demande rien.
            sender.round();
            assertEquals(3, pc.requests.size());
        }
    }

    @Test
    public void duplicatesRefusalsAndBusyPc() throws Exception {
        Added added = added();
        Added.Entry dup = added.add(sound(added, "déjà là"), "mp3", null, "Bruh", null, null);
        Added.Entry priv = added.add(null, null, "https://www.instagram.com/reel/prive/", "Son", null, null);
        Added.Entry busy = added.add(null, null, "https://vm.tiktok.com/ZM1/", "Son", null, null);
        try (FakePc pc = new FakePc(line -> {
            if (line.contains("/api/sound/add")) return "200 {\"id\":\"pc-old\",\"duplicate\":true}";
            if (line.contains("prive")) return "400 {\"error\":\"vidéo privée\"}";
            return "400 {\"error\":\"un son est déjà en train d'être récupéré : attends qu'il arrive\"}";
        })) {
            Sender sender = sender(added, pc.pc());
            sender.round();
            assertTrue(added.find(dup.uid).duplicate);
            assertEquals("pc-old", added.find(dup.uid).pc);
            assertEquals("vidéo privée", added.find(priv.uid).error);
            // PC occupé : on réessaiera plus tard, pas tout de suite.
            assertNull(added.find(busy.uid).error);
            int before = pc.requests.size();
            sender.round();
            assertEquals(before, pc.requests.size());
        }
    }

    @Test
    public void sendsLaterEditsAndNoticesAnOldPc() throws Exception {
        Added added = added();
        Added.Entry a = added.add(sound(added, "son"), "mp3", null, "Bip", null, null);
        added.sent(a.uid, "pc-1", false);
        added.edit(a.uid, "Bip bip", "🔔", "");
        try (FakePc pc = new FakePc(line -> line.contains("/api/sound/edit") ? "200 {\"ok\":true}" : "404 {}")) {
            Sender sender = sender(added, pc.pc());
            sender.round();
            assertFalse(added.find(a.uid).dirty);
            assertTrue(pc.requests.get(0).startsWith("POST /api/sound/edit?t=" + CODE + "&id=pc-1&name=Bip%20bip&emoji=%F0%9F%94%94&cat= "));

            added.add(sound(added, "autre"), "mp3", null, "Autre", null, null);
            sender.round();
            assertTrue(sender.oldPc);
            assertEquals(1, added.waiting());
        }
    }

    @Test
    public void noPcNoTrip() throws Exception {
        Added added = added();
        added.add(sound(added, "son"), "mp3", null, "Bip", null, null);
        sender(added, null).round();
        assertEquals(1, added.waiting());
    }

    @Test
    public void readsTheFreesoundKey() throws Exception {
        try (FakePc pc = new FakePc(line -> "200 {\"key\":\" abc \"}")) {
            assertEquals("abc", Sender.freesoundKey(pc.pc()));
            pc.answer = line -> "200 {\"key\":null}";
            assertNull(Sender.freesoundKey(pc.pc()));
        }
    }

}
