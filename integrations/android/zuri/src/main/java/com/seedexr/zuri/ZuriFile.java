package com.seedexr.zuri;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntFunction;

/**
 * A loaded .zur file. Its images are decoded by the platform: on Android {@link ZuriImages}
 * (BitmapFactory); elsewhere hand them back with {@link #setImage}. Close it after the
 * instances made of it.
 */
public final class ZuriFile implements AutoCloseable {
    long handle;

    /** Loads a .zur file's bytes. */
    public ZuriFile(byte[] data) throws ZuriException {
        handle = Native.fileLoad(data);
        if (handle == 0) {
            throw new ZuriException("cannot load the file");
        }
    }

    /** Its artboards' names, in order. */
    public List<String> artboards() {
        return names(Native.artboardCount(handle), i -> Native.artboardName(handle, i));
    }

    /** Its image assets, by id: each one's encoded bytes are {@link #imageBytes}. */
    public int[] imageIds() {
        int[] ids = new int[Native.imageCount(handle)];
        for (int i = 0; i < ids.length; i++) {
            ids[i] = Native.imageId(handle, i);
        }
        return ids;
    }

    /** An image asset's encoded bytes (PNG, JPEG, WebP), or null. */
    public byte[] imageBytes(int id) {
        return Native.imageBytes(handle, id);
    }

    /** An image decoded: straight RGBA8, rows from the top. */
    public boolean setImage(int id, int width, int height, byte[] rgba) {
        return Native.setImage(handle, id, width, height, rgba);
    }

    @Override
    public void close() {
        Native.fileFree(handle);
        handle = 0;
    }

    static String text(byte[] utf8) {
        return utf8 == null ? "" : new String(utf8, StandardCharsets.UTF_8);
    }

    /** The {@code count} names the ABI reads out by index. */
    static List<String> names(int count, IntFunction<byte[]> name) {
        List<String> names = new ArrayList<>();
        for (int i = 0; i < count; i++) {
            names.add(text(name.apply(i)));
        }
        return names;
    }

    static byte[] utf8(String text) {
        return text.getBytes(StandardCharsets.UTF_8);
    }
}
