package com.seedexr.zuri;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import org.junit.Test;
import org.junit.runner.RunWith;

/**
 * The library on Android (an emulator, in CI): what the host test cannot reach there, the
 * images BitmapFactory decodes and the view that draws and takes touches. (The rest is the host's
 * test, scripts/verify-android.sh, run here too by the same Java layer.)
 */
@RunWith(AndroidJUnit4.class)
public class ZuriTest {
    static ZuriInstance instance(String name) throws Exception {
        try (InputStream in = InstrumentationRegistry.getInstrumentation().getContext().getAssets().open(name + ".zur")) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] chunk = new byte[8192];
            for (int n; (n = in.read(chunk)) > 0; ) {
                bytes.write(chunk, 0, n);
            }
            return new ZuriInstance(ZuriImages.decode(new ZuriFile(bytes.toByteArray())), 0);
        }
    }

    static int[] pixel(byte[] rgba, int width, int x, int y) {
        int at = (y * width + x) * 4;
        return new int[] { rgba[at] & 255, rgba[at + 1] & 255, rgba[at + 2] & 255, rgba[at + 3] & 255 };
    }

    @Test
    public void imagesAreDecodedTheRightWayUp() throws Exception {
        ZuriInstance image = instance("image");
        image.advance(0);
        byte[] px = new byte[64 * 64 * 4];
        assertTrue(image.render(px, 64, 64, 0));
        assertArrayEquals(new int[] { 255, 0, 0, 255 }, pixel(px, 64, 32, 8));
        assertArrayEquals(new int[] { 0, 0, 255, 255 }, pixel(px, 64, 32, 56));
    }

    @Test
    public void aTranslucentImageIsPremultipliedOnce() throws Exception {
        // Red at half alpha: premultiplied once (128, 0, 0, 128); twice it would be (64, 0, 0, 128).
        ZuriInstance image = instance("translucent");
        image.advance(0);
        byte[] px = new byte[16 * 16 * 4];
        image.render(px, 16, 16, 0);
        int[] red = pixel(px, 16, 8, 8);
        assertEquals(128, red[3]);
        assertTrue(java.util.Arrays.toString(red), Math.abs(red[0] - 128) <= 1);
    }

    @Test
    public void theViewDrawsAndATapFiresItsEvent() throws Exception {
        ZuriInstance button = instance("button");
        List<String> heard = new ArrayList<>();
        float[] clicks = new float[1];
        // (All on the main thread, the instance's one: the view, not attached, posts no frames.)
        InstrumentationRegistry.getInstrumentation().runOnMainSync(() -> {
            ZuriView view = new ZuriView(InstrumentationRegistry.getInstrumentation().getTargetContext());
            view.setInstance(button);
            view.setListener(heard::add);
            view.measure(View.MeasureSpec.makeMeasureSpec(320, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(160, View.MeasureSpec.EXACTLY));
            view.layout(0, 0, 320, 160);
            Bitmap drawn = Bitmap.createBitmap(320, 160, Bitmap.Config.ARGB_8888);
            view.draw(new Canvas(drawn));
            assertEquals("the button's body", 0xff4f7cff, drawn.getPixel(100, 80));
            long now = SystemClock.uptimeMillis();
            for (int action : new int[] { MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP }) {
                MotionEvent touch = MotionEvent.obtain(now, now, action, 160, 80, 0);
                assertTrue(view.onTouchEvent(touch));
                touch.recycle();
            }
            view.doFrame(System.nanoTime());
            clicks[0] = button.number("clicks");
        });
        assertEquals(List.of("clicked"), heard);
        assertEquals(1f, clicks[0], 0f);
    }

    /** A drag 100 pixels up over the scene, at the top of a list: how far the list went. */
    static int dragInAList(ZuriInstance scene, int width, int height) {
        int[] went = new int[1];
        InstrumentationRegistry.getInstrumentation().runOnMainSync(() -> {
            Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
            ZuriView view = new ZuriView(context);
            view.setInstance(scene);
            LinearLayout rows = new LinearLayout(context);
            rows.setOrientation(LinearLayout.VERTICAL);
            rows.addView(view, width, height);
            rows.addView(new View(context), width, 2000);
            ScrollView list = new ScrollView(context);
            list.addView(rows);
            list.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(600, View.MeasureSpec.EXACTLY));
            list.layout(0, 0, width, 600);
            scene.advance(0);
            view.draw(new Canvas(Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)));
            long began = SystemClock.uptimeMillis();
            // (Down at (160, 140), up 100 pixels in ten steps, and the finger lifts.)
            for (int step = 0; step <= 11; step++) {
                int action = step == 0 ? MotionEvent.ACTION_DOWN : step == 11 ? MotionEvent.ACTION_UP : MotionEvent.ACTION_MOVE;
                MotionEvent touch = MotionEvent.obtain(began, began + step * 16, action, 160, 140 - 10 * Math.min(step, 10), 0);
                list.dispatchTouchEvent(touch);
                touch.recycle();
                scene.advance(0);
            }
            went[0] = list.getScrollY();
        });
        return went[0];
    }

    @Test
    public void aDragInAListIsTheScenesWhereItScrolls() throws Exception {
        // (Four times its 80 x 120: its Layout that scrolls is at (40, 40), 240 x 200.)
        ZuriInstance scroll = instance("scroll");
        assertEquals("the list stays", 0, dragInAList(scroll, 320, 480));
        assertTrue("and the scene goes: " + scroll.number("scrolled"), scroll.number("scrolled") > 0);
        // A scene that does not scroll leaves the drag to the list, and nothing in it is clicked.
        ZuriInstance button = instance("button");
        assertTrue("the list goes", dragInAList(button, 320, 160) > 0);
        assertEquals(0f, button.number("clicks"), 0f);
        assertTrue(button.pollEvents().isEmpty());
    }
}
