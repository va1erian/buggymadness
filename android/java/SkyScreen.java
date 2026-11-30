package com.buggymadness.game;

// The second display of a handheld with two (Retroid Pocket Duo): a
// Presentation holding one surface, which the game draws its course map to
// (src/second_screen/android.rs). The activity keeps it in step with the
// displays that come and go through sync() and dismissCurrent().

import android.app.Activity;
import android.app.Presentation;
import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.util.Log;
import android.view.Display;
import android.view.SurfaceHolder;
import android.view.SurfaceView;

import quad_native.QuadNative;

class SkyScreen extends Presentation implements SurfaceHolder.Callback {
    private static SkyScreen current;

    private SkyScreen(Context context, Display display) {
        super(context, display);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        SurfaceView surface = new SurfaceView(getContext());
        surface.getHolder().addCallback(this);
        setContentView(surface);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {}

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        QuadNative.secondarySurface(holder.getSurface(), width, height);
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        QuadNative.secondarySurfaceGone();
    }

    /**
     * The display the game is not on, if there is one: a presentation display
     * where the system offers it, else any other that is on.
     */
    private static Display otherDisplay(Activity activity, DisplayManager manager) {
        Display here = activity.getWindow().getDecorView().getDisplay();
        int hereId = here != null ? here.getDisplayId() : Display.DEFAULT_DISPLAY;
        Display[] found = manager.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION);
        if (found.length == 0) {
            found = manager.getDisplays();
        }
        for (Display display : found) {
            if (display.getDisplayId() != hereId && display.getState() != Display.STATE_OFF) {
                return display;
            }
        }
        return null;
    }

    /** Puts the course map on the other display, or takes it down when that is gone. */
    static void sync(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                DisplayManager manager =
                    (DisplayManager) activity.getSystemService(Context.DISPLAY_SERVICE);
                Display display = otherDisplay(activity, manager);
                if (current != null
                        && (display == null
                            || current.getDisplay().getDisplayId() != display.getDisplayId())) {
                    dismissCurrent();
                }
                if (current == null && display != null) {
                    try {
                        current = new SkyScreen(activity, display);
                        current.show();
                    } catch (RuntimeException e) {
                        // A display the app may not present on.
                        Log.w("SAPP", "second screen: " + e);
                        current = null;
                    }
                }
            }
        });
    }

    static void dismissCurrent() {
        if (current != null) {
            current.dismiss();
            current = null;
        }
    }
}
