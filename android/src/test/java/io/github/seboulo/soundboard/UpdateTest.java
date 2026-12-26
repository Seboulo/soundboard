package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import org.junit.Test;

public class UpdateTest {
    @Test
    public void readsTheVersionOfLatestJson() {
        assertEquals("3.11.0", Update.version("{\"version\":\"3.11.0\",\"notes\":\"…\"}"));
        assertNull(Update.version("<html>page d'erreur</html>"));
        assertNull(Update.version("{\"version\":\"v3\"}"));
    }

    @Test
    public void comparesVersionsNumberByNumber() {
        assertTrue(Update.newer("3.10.0", "3.9.0"));
        assertTrue(Update.newer("4.0.0", "3.10.2"));
        assertFalse(Update.newer("3.10.0", "3.10.0"));
        assertFalse(Update.newer("3.9.9", "3.10.0"));
        assertFalse(Update.newer(null, "3.10.0"));
    }

    @Test
    public void downloadShowsProgressAndNoticesACut() throws IOException {
        List<Integer> seen = new ArrayList<>();
        byte[] data = new byte[200_000];
        Update.copy(new ByteArrayInputStream(data), new ByteArrayOutputStream(), 1_000_000, data.length, seen::add);
        assertEquals(Integer.valueOf(100), seen.get(seen.size() - 1));
        try {
            Update.copy(new ByteArrayInputStream(data), new ByteArrayOutputStream(), 1_000_000, data.length + 1, null);
            fail("coupé");
        } catch (IOException expected) {
            // la connexion a lâché avant la fin
        }
    }
}
