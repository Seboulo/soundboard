package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;

/** Mêmes pages d'exemple que les tests du PC (online.rs). */
public class WebTest {
    @Test
    public void readsMyInstantsResults() {
        String html = "<div class=\"instant\">\n"
                + "<button class=\"small-button\" onclick=\"play('/media/sounds/bruh.mp3', 'loader-1', 'bruh-1')\"></button>\n"
                + "<a href=\"/fr/instant/bruh/\" class=\"instant-link link-secondary\">BRUH</a></div>\n"
                + "<div class=\"instant\"><button onclick=\"play('/media/sounds/sad_trombone.mp3', 'loader-2', 'x')\"></button>\n"
                + "<a href=\"/fr/instant/sad/\" class=\"instant-link\">Sad &amp; slow</a></div>\n"
                + "<div class=\"instant\"><button onclick=\"play('/media/sounds/no-name.mp3')\"></button></div>\n"
                + "<button onclick=\"play('/media/sounds/bruh.mp3')\"></button>";
        List<Web.Found> found = Web.parseMyInstants(html);
        assertEquals(3, found.size());
        assertEquals("BRUH", found.get(0).name);
        assertEquals("https://www.myinstants.com/media/sounds/bruh.mp3", found.get(0).url);
        assertEquals("Sad & slow", found.get(1).name);
        assertEquals("no name", found.get(2).name);
    }

    @Test
    public void readsFreesoundResultsAndDropsOtherHosts() throws Exception {
        String json = "{\"results\":["
                + "{\"id\":1,\"name\":\"Dog_bark.WAV\",\"previews\":{\"preview-hq-mp3\":\"https://cdn.freesound.org/previews/0/1_2-hq.mp3\"}},"
                + "{\"id\":2,\"name\":\"evil\",\"previews\":{\"preview-hq-mp3\":\"https://evil.example/x.mp3\"}}]}";
        List<Web.Found> found = Web.parseFreesound(json);
        assertEquals(1, found.size());
        assertEquals("Dog bark", found.get(0).name);
        try {
            Web.parseFreesound("<html>");
            fail();
        } catch (Web.Refused expected) {
            // message clair
        }
    }

    @Test
    public void onlyAcceptsSoundsFromTheTwoSites() {
        assertTrue(Web.searchResult("https://www.myinstants.com/media/sounds/bruh.mp3"));
        assertTrue(Web.searchResult("https://cdn.freesound.org/previews/0/1_2-hq.mp3"));
        assertFalse(Web.searchResult("https://www.myinstants.com.evil.example/media/sounds/x.mp3"));
        assertFalse(Web.searchResult("http://192.168.1.2/x.mp3"));
        assertFalse(Web.searchResult(null));
    }

    @Test
    public void knowsWhichLinksNeedThePc() {
        assertTrue(Web.needsPc("https://www.youtube.com/watch?v=x"));
        assertTrue(Web.needsPc("https://youtu.be/x"));
        assertTrue(Web.needsPc("https://vm.tiktok.com/ZM1/"));
        assertTrue(Web.needsPc("https://www.instagram.com/reel/x/"));
        assertTrue(Web.needsPc("https://x.com/a/status/1"));
        assertFalse(Web.needsPc("https://notyoutube.com/x"));
        assertFalse(Web.needsPc("https://example.com/son.mp3"));
        assertFalse(Web.needsPc("file:///sdcard/x"));
        assertTrue(Web.spotify("https://open.spotify.com/track/1"));
        assertEquals("https://vm.tiktok.com/ZM1/", Web.firstLink("Regarde ça ! https://vm.tiktok.com/ZM1/ trop drôle"));
        assertEquals("https://youtu.be/abc", Web.firstLink("(https://youtu.be/abc)."));
        assertNull(Web.firstLink("pas de lien"));
    }

    private static String sniff(String start) {
        byte[] b = start.getBytes(StandardCharsets.ISO_8859_1);
        return Web.sniff(b, b.length);
    }

    @Test
    public void recognisesSoundFormats() {
        assertEquals("wav", sniff("RIFF\0\0\0\0WAVEfmt "));
        assertEquals("flac", sniff("fLaC\0\0"));
        assertEquals("ogg", sniff("OggS\0\2\0\0\0\0\0\0\0\0\u0001vorbis"));
        assertNull(sniff("OggS\0\2\0\0\0\0\0\0\0\0OpusHead"));
        assertEquals("m4a", sniff("\0\0\0\u0020ftypM4A "));
        assertEquals("mp3", sniff("ID3\u0004\0"));
        assertEquals("mp3", Web.sniff(new byte[] {(byte) 0xff, (byte) 0xfb, (byte) 0x90}, 3));
        assertEquals("aac", Web.sniff(new byte[] {(byte) 0xff, (byte) 0xf1, 0x50}, 3));
        assertNull(sniff("<!DOCTYPE html>"));
        assertNull(sniff(""));
    }

    @Test
    public void refusesWhatIsTooBig() throws Exception {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        assertEquals(10, Web.copy(new ByteArrayInputStream(new byte[10]), out, 10));
        try {
            Web.copy(new ByteArrayInputStream(new byte[11]), new ByteArrayOutputStream(), 10);
            fail();
        } catch (Web.TooBig expected) {
            // refusé
        }
    }
}
