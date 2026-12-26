package com.seedexr.zuri;

/** The JNI shim's methods (src/main/cpp/zuri_jni.c): the runtime's C ABI, one call each. */
final class Native {
    static {
        System.loadLibrary("zuri_jni");
    }

    private Native() {}

    static native byte[] lastError();

    static native long fileLoad(byte[] data);
    static native void fileFree(long file);
    static native int artboardCount(long file);
    static native byte[] artboardName(long file, int index);
    static native int imageCount(long file);
    static native int imageId(long file, int index);
    static native byte[] imageBytes(long file, int id);
    static native boolean setImage(long file, int id, int width, int height, byte[] rgba);

    static native long instanceNew(long file, int artboard);
    static native void instanceFree(long inst);
    static native float width(long inst);
    static native float height(long inst);
    static native int animationCount(long inst);
    static native byte[] animationName(long inst, int index);
    static native int stateMachineCount(long inst);
    static native byte[] stateMachineName(long inst, int index);
    static native boolean playAnimation(long inst, int index);
    static native boolean playStateMachine(long inst, int index);
    static native boolean advance(long inst, float seconds);
    static native boolean setNumber(long inst, byte[] name, float value);
    static native boolean setColor(long inst, byte[] name, int argb);
    static native boolean setString(long inst, byte[] name, byte[] value);
    static native boolean fire(long inst, byte[] name);
    static native boolean getNumber(long inst, byte[] name, float[] out);
    static native byte[] getString(long inst, byte[] name);
    static native boolean pointer(long inst, int kind, float x, float y);
    static native void setDragThreshold(long inst, float pixels);
    static native boolean canScroll(long inst);
    static native int pollEvents(long inst);
    static native byte[] eventName(long inst, int index);
    static native boolean render(long inst, byte[] rgba, int width, int height, int fit);
}
