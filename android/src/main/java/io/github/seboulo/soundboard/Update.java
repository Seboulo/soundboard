package io.github.seboulo.soundboard;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.os.Build;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Mise à jour de l'appli sans navigateur : la dernière version publiée sur GitHub
 * est téléchargée dans l'appli, puis Android demande « Mettre à jour ? ».
 * Android n'installe par-dessus qu'un APK signé avec la même clé : les sons restent.
 */
final class Update {
    static final String LATEST = "https://github.com/Seboulo/soundboard/releases/latest/download/latest.json";
    static final String APK = "https://github.com/Seboulo/soundboard/releases/latest/download/Soundboard.apk";
    static final String DONE = "io.github.seboulo.soundboard.INSTALLED";
    private static final long MAX = 200L * 1024 * 1024;

    interface Progress {
        void at(int percent);
    }

    private Update() {}

    /** Numéro de la dernière version publiée (le même pour le PC et le téléphone). */
    static String latest() throws IOException {
        HttpURLConnection c = open(LATEST);
        try (InputStream in = c.getInputStream()) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            copy(in, out, 1024 * 1024, -1, null);
            return version(out.toString("UTF-8"));
        } finally {
            c.disconnect();
        }
    }

    /** « version » de latest.json, ou null s'il n'est pas lisible. */
    static String version(String json) {
        try {
            String v = new JSONObject(json).optString("version", "");
            return v.matches("\\d+\\.\\d+\\.\\d+") ? v : null;
        } catch (JSONException e) {
            return null;
        }
    }

    /** a est plus récent que b (numéros « 3.10.0 »). */
    static boolean newer(String a, String b) {
        if (a == null || b == null) return false;
        String[] x = a.split("\\."), y = b.split("\\.");
        for (int i = 0; i < 3; i++) {
            int d = Integer.parseInt(x[i]) - Integer.parseInt(y[i]);
            if (d != 0) return d > 0;
        }
        return false;
    }

    /** Télécharge l'APK dans le cache de l'appli. */
    static File download(Context context, Progress progress) throws IOException {
        File dir = new File(context.getCacheDir(), "update");
        if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException("cache plein");
        File part = new File(dir, "Soundboard.apk.part");
        File apk = new File(dir, "Soundboard.apk");
        HttpURLConnection c = open(APK);
        c.setReadTimeout(30_000);
        try (InputStream in = c.getInputStream(); OutputStream out = new FileOutputStream(part)) {
            if (c.getResponseCode() != 200) throw new IOException("GitHub a répondu " + c.getResponseCode());
            copy(in, out, MAX, c.getContentLengthLong(), progress);
        } finally {
            c.disconnect();
        }
        if (!part.renameTo(apk)) throw new IOException("cache plein");
        return apk;
    }

    /** L'APK est bien cette appli, en plus récent ; sinon l'explication. */
    static String check(Context context, File apk) {
        PackageManager pm = context.getPackageManager();
        PackageInfo info = pm.getPackageArchiveInfo(apk.getPath(), 0);
        if (info == null) return "Le fichier téléchargé est abîmé. Réessaie.";
        if (!context.getPackageName().equals(info.packageName)) return "Ce fichier n'est pas la soundboard.";
        if (info.versionName != null && !newer(info.versionName, BuildConfig.VERSION_NAME)) return "Tu as déjà la dernière version.";
        return null;
    }

    /** Remet l'APK à Android, qui affiche « Mettre à jour ? » (réponse dans {@link #DONE}). */
    static void install(Context context, File apk) throws IOException {
        PackageInstaller installer = context.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(context.getPackageName());
        int id = installer.createSession(params);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            try (InputStream in = new FileInputStream(apk); OutputStream out = session.openWrite("Soundboard.apk", 0, apk.length())) {
                copy(in, out, MAX, -1, null);
                session.fsync(out);
            }
            Intent back = new Intent(context, MainActivity.class).setAction(DONE);
            int flags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
            session.commit(PendingIntent.getActivity(context, id, back, flags).getIntentSender());
        } catch (IOException | RuntimeException e) {
            installer.abandonSession(id);
            throw e;
        }
    }

    /** Le téléchargement est fini : l'APK peut partir. */
    static void clean(Context context) {
        File dir = new File(context.getCacheDir(), "update");
        File[] files = dir.listFiles();
        if (files != null) for (File f : files) //noinspection ResultOfMethodCallIgnored
            f.delete();
    }

    private static HttpURLConnection open(String url) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(10_000);
        c.setReadTimeout(20_000);
        c.setRequestProperty("User-Agent", "Soundboard-Android/" + BuildConfig.VERSION_NAME);
        return c;
    }

    static void copy(InputStream in, OutputStream out, long max, long total, Progress progress) throws IOException {
        byte[] buf = new byte[64 * 1024];
        long done = 0;
        int shown = -1;
        for (int n; (n = in.read(buf)) > 0; ) {
            done += n;
            if (done > max) throw new IOException("fichier trop gros");
            out.write(buf, 0, n);
            if (progress != null && total > 0) {
                int p = (int) (done * 100 / total);
                if (p != shown) progress.at(shown = Math.min(p, 100));
            }
        }
        if (total > 0 && done != total) throw new IOException("téléchargement coupé");
    }
}
