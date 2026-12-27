package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;

import org.junit.Test;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.UnaryOperator;

public class PcTest {
    private static final String CODE = "0123456789abcdef0123456789abcdef";

    @Test
    public void readsTheQrCodeLink() {
        Pc pc = Pc.parse(" http://192.168.1.99:7878/?t=" + CODE + " ");
        assertEquals("http://192.168.1.99:7878", pc.base);
        assertEquals(CODE, pc.token);
        // Ce qui est gardé se relit tel quel.
        assertEquals(pc.link(), Pc.parse(pc.link()).link());
    }

    /** La même valeur est vérifiée du côté du PC (phone.rs). */
    @Test
    public void provesTheCodeWithoutGivingIt() {
        assertEquals("54570ef5e1f2e7ffd67401ca", Pc.proof(CODE, "00112233445566778899aabbccddeeff"));
    }

    @Test
    public void findsThePcAtItsNewAddress() throws Exception {
        List<String> seen = new CopyOnWriteArrayList<>();
        try (ServerSocket other = new ServerSocket(0, 50, InetAddress.getByName("127.0.0.7"));
                ServerSocket moved = new ServerSocket(other.getLocalPort(), 50, InetAddress.getByName("127.0.0.200"))) {
            answer(other, seen, n -> "un autre appareil du reseau");
            answer(moved, seen, n -> Pc.proof(CODE, n));
            Pc lost = Pc.parse("http://127.0.0.3:" + other.getLocalPort() + "/?t=" + CODE);
            // Sur un autre réseau, on ne cherche pas. Vérifié avant la recherche : après,
            // une connexion encore en route vers 127.0.0.7 peut arriver en retard.
            assertNull(lost.search(List.of("192.168.1.20")));
            assertEquals(List.of(), seen);
            assertEquals("http://127.0.0.200:" + other.getLocalPort() + "/?t=" + CODE, lost.search(List.of("10.0.0.4", "127.0.0.1")).link());
            // Le code n'est donné à personne.
            assertFalse(seen.isEmpty());
            for (String request : seen) assertFalse(request, request.contains(CODE));
        }
    }

    private static void answer(ServerSocket server, List<String> seen, UnaryOperator<String> answer) {
        new Thread(() -> {
            while (true) {
                try (Socket s = server.accept()) {
                    BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream()));
                    String request = in.readLine();
                    seen.add(request);
                    for (String line = in.readLine(); line != null && !line.isEmpty(); ) line = in.readLine();
                    String body = answer.apply(request.split("[= ]")[2]);
                    s.getOutputStream().write(("HTTP/1.1 200 OK\r\nContent-Length: " + body.length() + "\r\nConnection: close\r\n\r\n" + body).getBytes());
                } catch (IOException e) {
                    return;
                }
            }
        }).start();
    }

    /** Une adresse impossible fermait l'appli, puis à chaque ouverture. */
    @Test
    public void refusesImpossibleAddresses() {
        for (String host : new String[] {"192.168.1.999", "192.168.1.256:7878", "192.168.1.20:0", "192.168.1.20:65536", "192.168.1.20:99999"}) {
            assertNull(host, Pc.parse("http://" + host + "/?t=" + CODE));
        }
        assertEquals("http://192.168.1.20:65535", Pc.parse("http://192.168.1.20:65535/?t=" + CODE).base);
        assertEquals("http://192.168.1.20", Pc.parse("http://192.168.001.020:80/?t=" + CODE).base);
    }

    @Test
    public void refusesOtherLinks() {
        assertNull(Pc.parse(null));
        assertNull(Pc.parse("http://192.168.1.99:7878/"));
        assertNull(Pc.parse("http://8.8.8.8:7878/?t=" + CODE));
        assertNull(Pc.parse("http://999.1.1.1:7878/?t=" + CODE));
        assertNull(Pc.parse("http://exemple.fr/?t=" + CODE));
        assertNull(Pc.parse("https://192.168.1.99/?t=" + CODE));
        assertNull(Pc.parse("http://192.168.1.99@exemple.fr/?t=" + CODE));
        assertNull(Pc.parse("http://192.168.1.99:7878/?t=" + CODE + "&x=1"));
    }
}
