package quad_native;

import android.view.Surface;

// miniquad's native callbacks, plus the game's own gamepad bridge
// (src/input/android.rs). Java ties MainActivity to the app's package, so the
// natives live in this fixed-name class instead, where the Rust side can find
// them by symbol name.
public class QuadNative {
    // belongs to MainActivity class
    public native static void activityOnCreate(Object activity);
    public native static void activityOnResume();
    public native static void activityOnPause();
    public native static void activityOnDestroy();

    // belongs to QuadSurface class
    public native static void surfaceOnSurfaceCreated(Surface surface);
    public native static void surfaceOnSurfaceDestroyed(Surface surface);
    public native static void surfaceOnTouch(int id, int phase, float x, float y);
    public native static void surfaceOnSurfaceChanged(Surface surface, int width, int height);
    public native static void surfaceOnKeyDown(int keycode);
    public native static void surfaceOnKeyUp(int keycode);
    public native static void surfaceOnCharacter(int character);

    // the game's gamepad bridge
    /** Returns whether the game took the key, so it is not also typed. */
    public native static boolean padButton(int keycode, boolean down);
    public native static void padAxes(float leftX, float leftY, float rightX, float rightY,
                                      float leftTrigger, float rightTrigger,
                                      float hatX, float hatY);
    public native static void padConnected(boolean connected);

    // the second screen (src/second_screen/android.rs): the surface of the
    // presentation on the other display, which the game draws its course map to
    public native static void secondarySurface(Surface surface, int width, int height);
    public native static void secondarySurfaceGone(Surface surface);
}
