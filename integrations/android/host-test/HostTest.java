import com.seedexr.zuri.ZuriException;
import com.seedexr.zuri.ZuriFile;
import com.seedexr.zuri.ZuriInstance;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;

/**
 * The Android library's Java layer and JNI shim on the host's JVM (scripts/verify-android.sh):
 * the Swift package's tests again, but for the images, which Android decodes (the emulator's
 * tests): here they are handed back as decoded.
 */
public final class HostTest {
    static Path fixtures;
    static int failed;

    static void check(boolean ok, String what) {
        System.out.println((ok ? "ok   " : "FAIL ") + what);
        failed += ok ? 0 : 1;
    }

    static ZuriInstance instance(String name) throws Exception {
        return new ZuriInstance(new ZuriFile(Files.readAllBytes(fixtures.resolve(name + ".zur"))), 0);
    }

    static int[] pixel(byte[] rgba, int width, int x, int y) {
        int at = (y * width + x) * 4;
        return new int[] { rgba[at] & 255, rgba[at + 1] & 255, rgba[at + 2] & 255, rgba[at + 3] & 255 };
    }

    public static void main(String[] args) throws Exception {
        fixtures = Path.of(args[0]);
        int[] blue = { 0x4f, 0x7c, 0xff, 0xff };

        ZuriInstance button = instance("button");
        check(button.file.artboards().equals(List.of("Button")), "the artboards");
        check(button.width() == 320 && button.height() == 160, "its size");
        check(button.animations().equals(List.of("idle", "hover", "press", "tick", "untick")), "its animations");
        check(button.stateMachines().equals(List.of("Button")), "its state machines");

        try {
            new ZuriFile("not a zur".getBytes());
            check(false, "a bad file throws");
        } catch (ZuriException e) {
            check(e.getMessage().startsWith("cannot load the file: ") && e.getMessage().length() > 22, "a bad file says why: " + e.getMessage());
        }

        button.advance(0);
        byte[] px = new byte[320 * 160 * 4];
        check(button.render(px, 320, 160, ZuriInstance.FIT_CONTAIN), "it renders");
        check(Arrays.equals(pixel(px, 320, 100, 80), blue), "the button's body");
        check(Arrays.equals(pixel(px, 320, 2, 2), new int[] { 0x0f, 0x12, 0x20, 0xff }), "the artboard's own fill");
        byte[] big = new byte[640 * 320 * 4];
        check(button.render(big, 640, 320, ZuriInstance.FIT_NONE | ZuriInstance.ALIGN_BOTTOM_RIGHT), "it renders aligned");
        check(pixel(big, 640, 100, 80)[3] == 0 && Arrays.equals(pixel(big, 640, 420, 240), blue), "in the bottom right");
        check(!button.render(new byte[10], 320, 160, 0), "a buffer of the wrong size is refused");

        // (A pointer is in pixels of the last render: the button whole again.)
        button.render(px, 320, 160, ZuriInstance.FIT_CONTAIN);
        check(button.pointer(ZuriInstance.POINTER_MOVE, 160, 80) && button.pointer(ZuriInstance.POINTER_DOWN, 160, 80)
                && button.pointer(ZuriInstance.POINTER_UP, 160, 80), "a click is the scene's");
        button.advance(1f / 60);
        check(button.pollEvents().equals(List.of("clicked")), "it fires its event");
        check(Float.valueOf(1).equals(button.number("clicks")), "and counts");
        check(button.pollEvents().isEmpty(), "polled once");

        check(button.setColor("accent", 0xffff3366) && !button.setNumber("accent", 1) && !button.setNumber("nothing", 1)
                && button.number("nothing") == null, "properties by type");
        button.advance(0);
        button.render(px, 320, 160, 0);
        check(Arrays.equals(pixel(px, 320, 100, 80), new int[] { 0xff, 0x33, 0x66, 0xff }), "the body in the accent");
        check(button.playAnimation("tick") && !button.playAnimation("nothing"), "plays by name");

        // A press that goes 6 pixels up a list: a tap within the 8 it has, a scroll by the 4 past 2.
        ZuriInstance scroll = instance("scroll");
        for (float past : new float[] { 0, 4 }) {
            scroll.advance(0);
            scroll.pointer(ZuriInstance.POINTER_DOWN, 40, 40);
            scroll.pointer(ZuriInstance.POINTER_MOVE, 40, 34);
            scroll.advance(0);
            scroll.pointer(ZuriInstance.POINTER_UP, 40, 34);
            check(Float.valueOf(past).equals(scroll.number("scrolled")), "a drag scrolls past its threshold: " + scroll.number("scrolled"));
            scroll.setDragThreshold(2);
        }
        check(scroll.canScroll(), "a scene with a Layout that scrolls can");
        scroll.close();

        // A 2 x 2 image, red over blue, handed back decoded (straight): stretched over 64 x 64.
        ZuriInstance image = instance("image");
        int[] ids = image.file.imageIds();
        check(ids.length == 1 && image.file.imageBytes(ids[0]).length > 0, "its image's bytes");
        byte[] redOverBlue = { (byte) 255, 0, 0, (byte) 255, (byte) 255, 0, 0, (byte) 255, 0, 0, (byte) 255, (byte) 255, 0, 0, (byte) 255, (byte) 255 };
        check(image.file.setImage(ids[0], 2, 2, redOverBlue) && !image.file.setImage(ids[0], 3, 3, redOverBlue), "handed back, of its size only");
        // (Sizes whose 32-bit product wraps to the array's length, 0: refused, not read past it.)
        check(!image.file.setImage(ids[0], 65536, 16384, new byte[0]) && !image.file.setImage(ids[0], Integer.MIN_VALUE, 2, new byte[0])
                && !image.file.setImage(ids[0], -1, -4, new byte[16]), "sizes that wrap or are negative are refused");
        image.advance(0);
        byte[] small = new byte[64 * 64 * 4];
        image.render(small, 64, 64, 0);
        check(Arrays.equals(pixel(small, 64, 32, 8), new int[] { 255, 0, 0, 255 }) && Arrays.equals(pixel(small, 64, 32, 56), new int[] { 0, 0, 255, 255 }),
                "the right way up");

        image.close();
        button.close();
        check(!button.advance(0) && button.pollEvents().isEmpty(), "closed, it does nothing");
        System.out.println(failed == 0 ? "OK (Android's Java layer on the host)" : failed + " FAILED");
        System.exit(failed == 0 ? 0 : 1);
    }
}
