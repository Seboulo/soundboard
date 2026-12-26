package io.github.seboulo.soundboard;

import android.content.Context;
import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMetadataRetriever;
import android.media.MediaMuxer;
import android.net.Uri;

import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;

/** Le son d'une vidéo du téléphone, et la durée d'un son. */
final class Extract {
    /** Plus long, ce n'est plus un son de soundboard. */
    static final long MAX_MS = 10 * 60_000;

    private Extract() {}

    /**
     * Copie la piste son (AAC, celle de presque toutes les vidéos de téléphone)
     * dans un fichier M4A, sans la réencoder : quelques secondes au plus.
     */
    static void audio(Context context, Uri video, File out) throws Web.Refused, IOException {
        MediaExtractor ex = new MediaExtractor();
        MediaMuxer mux = null;
        try {
            try {
                ex.setDataSource(context, video, null);
            } catch (IOException | RuntimeException e) {
                throw new Web.Refused("Le téléphone n'arrive pas à lire cette vidéo.", "format");
            }
            int track = -1;
            MediaFormat format = null;
            for (int i = 0; i < ex.getTrackCount(); i++) {
                MediaFormat f = ex.getTrackFormat(i);
                String mime = f.getString(MediaFormat.KEY_MIME);
                if (mime != null && mime.startsWith("audio/")) {
                    track = i;
                    format = f;
                    break;
                }
            }
            if (format == null) throw new Web.Refused("Cette vidéo n'a pas de son.", "format");
            if (!"audio/mp4a-latm".equals(format.getString(MediaFormat.KEY_MIME))) {
                throw new Web.Refused("Le son de cette vidéo n'est pas pris en charge. Envoie-la plutôt depuis le PC.", "format");
            }
            if (format.containsKey(MediaFormat.KEY_DURATION) && format.getLong(MediaFormat.KEY_DURATION) / 1000 > MAX_MS) {
                throw new Web.Refused("Cette vidéo dure plus de 10 minutes : trop long pour un son.", "long");
            }
            ex.selectTrack(track);
            mux = new MediaMuxer(out.getPath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            int to = mux.addTrack(format);
            mux.start();
            int size = format.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE) ? format.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE) : 0;
            ByteBuffer buf = ByteBuffer.allocate(Math.max(size, 256 * 1024));
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            long written = 0;
            for (int n; (n = ex.readSampleData(buf, 0)) >= 0; ex.advance()) {
                written += n;
                if (written > Web.MAX_BYTES) throw new Web.TooBig();
                boolean key = (ex.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0;
                info.set(0, n, ex.getSampleTime(), key ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
                mux.writeSampleData(to, buf, info);
            }
            if (written == 0) throw new Web.Refused("Cette vidéo n'a pas de son.", "format");
            mux.stop();
        } catch (IllegalStateException | IllegalArgumentException e) {
            throw new Web.Refused("Le téléphone n'arrive pas à sortir le son de cette vidéo.", "format");
        } finally {
            ex.release();
            if (mux != null) {
                try {
                    mux.release();
                } catch (IllegalStateException e) {
                    // déjà arrêté en route
                }
            }
        }
    }

    /** Durée en millisecondes ; {@code -1} si le téléphone ne sait pas lire ce fichier. */
    static long duration(File file) {
        MediaMetadataRetriever r = new MediaMetadataRetriever();
        try {
            r.setDataSource(file.getPath());
            String ms = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
            return ms == null ? -1 : Long.parseLong(ms);
        } catch (RuntimeException e) {
            return -1;
        } finally {
            try {
                r.release();
            } catch (IOException | RuntimeException e) {
                // rien à libérer
            }
        }
    }
}
