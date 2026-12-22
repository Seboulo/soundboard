package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import org.junit.Test;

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
