package com.seedexr.zuri;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import java.nio.ByteBuffer;

/** A file's image assets decoded by Android (BitmapFactory: PNG, JPEG, WebP) and handed back. */
public final class ZuriImages {
    private ZuriImages() {}

    /** Decodes each image asset of {@code file}; one that does not decode stays undrawn, as on every host. */
    public static ZuriFile decode(ZuriFile file) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        // (Straight, as the runtime takes it: an ARGB_8888 Bitmap's bytes are RGBA, here not premultiplied.)
        options.inPremultiplied = false;
        options.inPreferredConfig = Bitmap.Config.ARGB_8888;
        for (int id : file.imageIds()) {
            byte[] bytes = file.imageBytes(id);
            Bitmap bitmap = bytes == null ? null : BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
            if (bitmap == null) {
                continue;
            }
            ByteBuffer rgba = ByteBuffer.allocate(bitmap.getWidth() * bitmap.getHeight() * 4);
            bitmap.copyPixelsToBuffer(rgba);
            file.setImage(id, bitmap.getWidth(), bitmap.getHeight(), rgba.array());
            bitmap.recycle();
        }
        return file;
    }
}
