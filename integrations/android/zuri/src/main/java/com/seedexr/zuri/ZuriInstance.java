package com.seedexr.zuri;

import java.util.List;

/**
 * A playing artboard: animations or state machines, view-model properties, pointer input,
 * events, and its picture. Not thread-safe: use it from one thread (the UI one, for a view).
 */
public final class ZuriInstance implements AutoCloseable {
    /** How the artboard is scaled into the picture (ZURI_FIT_*). */
    public static final int FIT_CONTAIN = 0, FIT_COVER = 1, FIT_FILL = 2, FIT_NONE = 3, FIT_WIDTH = 4, FIT_HEIGHT = 5, FIT_SCALE_DOWN = 6;
    /** Where it sits in the room left over (ZURI_ALIGN_*): OR one into a fit. */
    public static final int ALIGN_CENTER = 0, ALIGN_TOP_LEFT = 1 << 8, ALIGN_TOP_CENTER = 2 << 8, ALIGN_TOP_RIGHT = 3 << 8, ALIGN_CENTER_LEFT = 4 << 8,
            ALIGN_CENTER_RIGHT = 5 << 8, ALIGN_BOTTOM_LEFT = 6 << 8, ALIGN_BOTTOM_CENTER = 7 << 8, ALIGN_BOTTOM_RIGHT = 8 << 8;
    /** A pointer's event (ZURI_POINTER_*). */
    public static final int POINTER_MOVE = 0, POINTER_DOWN = 1, POINTER_UP = 2, POINTER_EXIT = 3;

    long handle;
    /** The file it plays (kept: the instance reads it). */
    public final ZuriFile file;

    /** An instance of the artboard at {@code artboard}, playing what the file says plays first. */
    public ZuriInstance(ZuriFile file, int artboard) throws ZuriException {
        handle = Native.instanceNew(file.handle, artboard);
        if (handle == 0) {
            throw new ZuriException("cannot make artboard " + artboard);
        }
        this.file = file;
    }

    public float width() {
        return Native.width(handle);
    }

    public float height() {
        return Native.height(handle);
    }

    public List<String> animations() {
        return ZuriFile.names(Native.animationCount(handle), i -> Native.animationName(handle, i));
    }

    public List<String> stateMachines() {
        return ZuriFile.names(Native.stateMachineCount(handle), i -> Native.stateMachineName(handle, i));
    }

    /** Plays the animation of that name instead; false where there is none. */
    public boolean playAnimation(String name) {
        int at = animations().indexOf(name);
        return at >= 0 && Native.playAnimation(handle, at);
    }

    public boolean playStateMachine(String name) {
        int at = stateMachines().indexOf(name);
        return at >= 0 && Native.playStateMachine(handle, at);
    }

    /** Moves it on by {@code seconds}; whether the picture changed. */
    public boolean advance(float seconds) {
        return Native.advance(handle, seconds);
    }

    // View-model properties, by name or path ("card/title"): false where there is none of that type.
    public boolean setNumber(String name, float value) {
        return Native.setNumber(handle, ZuriFile.utf8(name), value);
    }

    public boolean setBool(String name, boolean value) {
        return setNumber(name, value ? 1 : 0);
    }

    public boolean setString(String name, String value) {
        return Native.setString(handle, ZuriFile.utf8(name), ZuriFile.utf8(value));
    }

    /** A color as 0xAARRGGBB (an Android color int). */
    public boolean setColor(String name, int argb) {
        return Native.setColor(handle, ZuriFile.utf8(name), argb);
    }

    public boolean fire(String name) {
        return Native.fire(handle, ZuriFile.utf8(name));
    }

    /** A number's (or a bool's, 0 or 1) value; null where there is none. */
    public Float number(String name) {
        float[] out = new float[1];
        return Native.getNumber(handle, ZuriFile.utf8(name), out) ? out[0] : null;
    }

    public String string(String name) {
        return ZuriFile.text(Native.getString(handle, ZuriFile.utf8(name)));
    }

    /** A pointer's event at (x, y), in pixels of the last render, y down; whether it was the scene's. */
    public boolean pointer(int kind, float x, float y) {
        return Native.pointer(handle, kind, x, y);
    }

    /** How far, in pixels of the last render, a press goes before it scrolls a Layout and is no tap: 8 until set. */
    public void setDragThreshold(float pixels) {
        Native.setDragThreshold(handle, pixels);
    }

    /** Whether a drag could ever scroll something of the scene: where not, let what is around it scroll. */
    public boolean canScroll() {
        return Native.canScroll(handle);
    }

    /** The events fired since the last poll, by name. */
    public List<String> pollEvents() {
        return ZuriFile.names(Native.pollEvents(handle), i -> Native.eventName(handle, i));
    }

    /**
     * Its picture into {@code rgba} (width * height * 4 bytes, rows from the top, premultiplied:
     * an ARGB_8888 Bitmap's bytes), drawn on the CPU; {@code fit} a FIT_ value OR an ALIGN_ one.
     */
    public boolean render(byte[] rgba, int width, int height, int fit) {
        return Native.render(handle, rgba, width, height, fit);
    }

    @Override
    public void close() {
        Native.instanceFree(handle);
        handle = 0;
    }
}
