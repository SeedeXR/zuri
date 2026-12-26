package com.seedexr.zuri;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.util.AttributeSet;
import android.view.Choreographer;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import java.nio.ByteBuffer;
import java.util.function.Consumer;

/**
 * Plays an instance in a View: advanced each display frame (Choreographer) while it is seen,
 * drawn at the view's pixels; a touch, and a mouse's hover, go to its state machine; a listener
 * hears its events.
 */
public class ZuriView extends View implements Choreographer.FrameCallback {
    private ZuriInstance instance;
    private int fit = ZuriInstance.FIT_CONTAIN;
    private Consumer<String> listener;
    private Bitmap bitmap;
    private byte[] pixels;
    private long last;
    private boolean shown, ticking;
    /** The finger (pointer id) of the open press, or -1: the scene has one pointer. */
    private int pressing = -1;

    public ZuriView(Context context) {
        super(context);
    }

    public ZuriView(Context context, AttributeSet attributes) {
        super(context, attributes);
    }

    /** Plays {@code instance} here (null: nothing). The view does not close it. */
    public void setInstance(ZuriInstance instance) {
        leave();
        this.instance = instance;
        tick();
        invalidate();
    }

    /** A ZuriInstance FIT_ value, OR an ALIGN_ one. */
    public void setFit(int fit) {
        this.fit = fit;
        invalidate();
    }

    /** Hears the events the instance fires, after the frame they fire in. */
    public void setListener(Consumer<String> listener) {
        this.listener = listener;
    }

    // Frames only while it is seen and has an instance: not hidden, its window not stopped (the
    // app in the background), not detached. (Aggregated visibility is all of those.)
    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        shown = visible;
        if (!visible) {
            leave();
        }
        tick();
    }

    @Override
    protected void onDetachedFromWindow() {
        shown = false;
        tick();
        leave();
        super.onDetachedFromWindow();
    }

    private void tick() {
        boolean on = shown && instance != null;
        if (on != ticking) {
            ticking = on;
            last = 0;
            if (on) {
                Choreographer.getInstance().postFrameCallback(this);
            } else {
                Choreographer.getInstance().removeFrameCallback(this);
            }
        }
    }

    @Override
    public void doFrame(long nanos) {
        if (instance != null) {
            // (At most a tenth of a second a frame: a pause does not leap the scene on.)
            float seconds = last == 0 ? 0 : Math.min((nanos - last) / 1e9f, 0.1f);
            last = nanos;
            if (instance.advance(seconds)) {
                invalidate();
            }
            // (Polled each frame, heard or not: the runtime keeps what is not polled.)
            for (String name : instance.pollEvents()) {
                if (listener != null) {
                    listener.accept(name);
                }
            }
        }
        if (ticking) {
            // (Once: a listener that took the instance away and gave another has asked already.)
            Choreographer.getInstance().removeFrameCallback(this);
            Choreographer.getInstance().postFrameCallback(this);
        }
    }

    // ponytail: the CPU's picture each frame, as the engines began; a GPU compositor (GLES or
    // Vulkan, zuri_instance_record) when a profile asks.
    @Override
    protected void onDraw(Canvas canvas) {
        int width = getWidth(), height = getHeight();
        if (instance == null || width <= 0 || height <= 0) {
            return;
        }
        if (bitmap == null || bitmap.getWidth() != width || bitmap.getHeight() != height) {
            bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            pixels = new byte[width * height * 4];
        }
        // (An ARGB_8888 Bitmap holds premultiplied RGBA bytes: the render's, as they are.)
        if (instance.render(pixels, width, height, fit)) {
            bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(pixels));
            canvas.drawBitmap(bitmap, 0, 0, null);
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (instance == null) {
            return false;
        }
        int action = event.getActionMasked();
        // The press follows the finger that began it; another finger is not the scene's.
        if (action == MotionEvent.ACTION_DOWN) {
            pressing = event.getPointerId(0);
            // (As far as Android lets a touch wander before it scrolls, at this screen's density.)
            instance.setDragThreshold(ViewConfiguration.get(getContext()).getScaledTouchSlop());
            instance.pointer(ZuriInstance.POINTER_DOWN, event.getX(), event.getY());
            // (A list around it takes a drag before the view hears of it: said at the press, or
            // it is too late. Of a scene that does not scroll the drag is the list's.)
            if (instance.canScroll() && getParent() != null) {
                getParent().requestDisallowInterceptTouchEvent(true);
            }
        } else if (action == MotionEvent.ACTION_CANCEL) {
            leave();
        } else {
            int at = pressing < 0 ? -1 : event.findPointerIndex(pressing);
            if (at < 0) {
                return true;
            }
            float x = event.getX(at), y = event.getY(at);
            boolean lifted = action == MotionEvent.ACTION_UP || (action == MotionEvent.ACTION_POINTER_UP && event.getActionIndex() == at);
            if (action == MotionEvent.ACTION_MOVE) {
                instance.pointer(ZuriInstance.POINTER_MOVE, x, y);
            } else if (lifted) {
                pressing = -1;
                instance.pointer(ZuriInstance.POINTER_UP, x, y);
                // (A finger does not hover: gone when it lifts, the scene's hovers left.)
                instance.pointer(ZuriInstance.POINTER_EXIT, x, y);
                performClick();
            }
        }
        invalidate();
        return true;
    }

    @Override
    public boolean onHoverEvent(MotionEvent event) {
        if (instance == null) {
            return false;
        }
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_HOVER_MOVE || action == MotionEvent.ACTION_HOVER_ENTER) {
            instance.pointer(ZuriInstance.POINTER_MOVE, event.getX(), event.getY());
        } else if (action == MotionEvent.ACTION_HOVER_EXIT) {
            instance.pointer(ZuriInstance.POINTER_EXIT, event.getX(), event.getY());
        }
        invalidate();
        return true;
    }

    /** A press still open leaves, as the runtime needs for every down: taken away, or the view gone. */
    private void leave() {
        if (pressing >= 0 && instance != null) {
            instance.pointer(ZuriInstance.POINTER_EXIT, 0, 0);
        }
        pressing = -1;
    }
}
