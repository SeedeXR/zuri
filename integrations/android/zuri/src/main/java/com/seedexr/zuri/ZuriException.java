package com.seedexr.zuri;

/** What the runtime said went wrong (zuri_last_error). */
public final class ZuriException extends Exception {
    private static final long serialVersionUID = 1L;

    ZuriException(String what) {
        super(what + ": " + ZuriFile.text(Native.lastError()));
    }
}
