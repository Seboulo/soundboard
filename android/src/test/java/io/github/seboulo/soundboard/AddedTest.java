package io.github.seboulo.soundboard;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

public class AddedTest {
    @Rule
    public TemporaryFolder tmp = new TemporaryFolder();

    private static File write(File f, String text) throws Exception {
        Files.write(f.toPath(), text.getBytes(StandardCharsets.UTF_8));
        return f;
    }

    @Test
    public void keepsSoundsAcrossRestartsWithoutDoubling() throws Exception {
        File dir = tmp.newFolder();
        Added added = new Added(dir);
        Added.Entry a = added.add(write(added.part(), "son A"), "mp3", "https://www.myinstants.com/media/sounds/a.mp3", " Coin coin ", "🦆", "Memes");
        assertEquals("Coin coin", a.name);
        assertTrue(added.file(a).isFile());
        // Le même fichier, ou le même résultat : le premier est rendu, rien n'est doublé.
        File again = write(added.part(), "son A");
        assertEquals(a.uid, added.add(again, "mp3", null, "Autre", null, null).uid);
        assertFalse(again.exists());
        assertEquals(a.uid, added.add(write(added.part(), "son A bis"), "mp3", a.url, "x", null, null).uid);
        assertEquals(1, added.all().size());
        // Même empreinte que share::key_of sur le PC.
        assertEquals(24, a.key.length());

        // Appli tuée en plein ajout : le fichier à moitié reçu part, la liste reste.
        write(added.part(), "à moitié");
        write(new File(dir, "orphelin.mp3"), "?");
        Added reopened = new Added(dir);
        assertEquals(1, reopened.all().size());
        assertEquals("🦆", reopened.find(a.uid).emoji);
        String[] left = dir.list();
        assertEquals(2, left.length); // added.json et le son
    }

    @Test
    public void followsTheTripToThePc() throws Exception {
        Added added = new Added(tmp.newFolder());
        Added.Entry a = added.add(write(added.part(), "son"), "wav", null, "Bip", null, null);
        Added.Entry link = added.add(null, null, "https://vm.tiktok.com/ZM1/", "Son en attente du PC", null, "Memes");
        assertTrue(link.isLink());
        assertEquals(2, added.waiting());

        // Avant l'envoi, un changement ne demande rien de plus.
        assertFalse(added.edit(a.uid, "Bip bip", "", null).dirty);
        assertFalse(added.forget(a.uid, true)); // pas encore sur le PC : gardé
        added.sent(a.uid, "pc-1", false);
        assertEquals(1, added.waiting());
        // Après l'envoi, le changement est à redire au PC, et le garde ici.
        Added.Entry edited = added.edit(a.uid, null, "🔔", "");
        assertTrue(edited.dirty);
        assertNull(edited.cat);
        assertEquals("Bip bip", edited.name);
        assertFalse(added.forget(a.uid, true));
        added.edited(a.uid);
        assertTrue(added.forget(a.uid, true));
        assertNull(added.find(a.uid));

        added.refused(link.uid, "vidéo privée");
        assertEquals(0, added.waiting());
        added.retry(link.uid);
        assertEquals(1, added.waiting());
    }

    @Test
    public void unreadableListKeepsTheFiles() throws Exception {
        File dir = tmp.newFolder();
        Added added = new Added(dir);
        Added.Entry a = added.add(write(added.part(), "son"), "mp3", null, "x", null, null);
        write(new File(dir, "added.json"), "{pas du json");
        assertNotNull(new Added(dir));
        // Liste abîmée : pas de plantage, et le son n'est pas effacé pour autant.
        assertTrue(new File(dir, a.uid + ".mp3").exists());
    }

    @Test
    public void cutsLongTextsWithoutBreakingEmoji() {
        assertEquals("ab", Added.clean(" ab ", 8, null));
        assertNull(Added.clean("  ", 8, null));
        assertEquals("👍🏽", Added.clean("👍🏽🔥🔥🔥🔥🔥🔥🔥", 2, null));
    }
}
