package com.buggymadness.game;

// miniquad's stock activity (miniquad 0.4 java/MainActivity.java), with the
// game's additions:
//
// - gamepad buttons and sticks go to the game's own bridge
//   (src/input/android.rs) rather than being typed as keys, since miniquad
//   only forwards keyboards and touches;
// - pads coming and going are reported, so the game knows one is there;
// - the screen stays on while racing, and fullscreen hides the system bars;
// - on a handheld with a second display (Retroid Pocket Duo), a Presentation
//   there shows the game's course map - see SkyScreen below.

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.hardware.display.DisplayManager;
import android.hardware.input.InputManager;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager.LayoutParams;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.LinearLayout;
import android.window.OnBackInvokedDispatcher;

import quad_native.QuadNative;

class QuadSurface
    extends
        SurfaceView
    implements
        View.OnTouchListener,
        View.OnKeyListener,
        SurfaceHolder.Callback {

    public QuadSurface(Context context){
        super(context);
        getHolder().addCallback(this);

        setFocusable(true);
        setFocusableInTouchMode(true);
        requestFocus();
        setOnTouchListener(this);
        setOnKeyListener(this);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        Log.i("SAPP", "surfaceCreated");
        QuadNative.surfaceOnSurfaceCreated(holder.getSurface());
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        Log.i("SAPP", "surfaceDestroyed");
        QuadNative.surfaceOnSurfaceDestroyed(holder.getSurface());
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        Log.i("SAPP", "surfaceChanged");
        QuadNative.surfaceOnSurfaceChanged(holder.getSurface(), width, height);
    }

    @Override
    public boolean onTouch(View v, MotionEvent event) {
        int pointerCount = event.getPointerCount();
        int action = event.getActionMasked();

        switch(action) {
        case MotionEvent.ACTION_MOVE: {
            for (int i = 0; i < pointerCount; i++) {
                QuadNative.surfaceOnTouch(event.getPointerId(i), 0, event.getX(i), event.getY(i));
            }
            break;
        }
        case MotionEvent.ACTION_UP: {
            QuadNative.surfaceOnTouch(event.getPointerId(0), 1, event.getX(0), event.getY(0));
            break;
        }
        case MotionEvent.ACTION_DOWN: {
            QuadNative.surfaceOnTouch(event.getPointerId(0), 2, event.getX(0), event.getY(0));
            break;
        }
        case MotionEvent.ACTION_POINTER_UP: {
            final int i = event.getActionIndex();
            QuadNative.surfaceOnTouch(event.getPointerId(i), 1, event.getX(i), event.getY(i));
            break;
        }
        case MotionEvent.ACTION_POINTER_DOWN: {
            final int i = event.getActionIndex();
            QuadNative.surfaceOnTouch(event.getPointerId(i), 2, event.getX(i), event.getY(i));
            break;
        }
        case MotionEvent.ACTION_CANCEL: {
            for (int i = 0; i < pointerCount; i++) {
                QuadNative.surfaceOnTouch(event.getPointerId(i), 3, event.getX(i), event.getY(i));
            }
            break;
        }
        default:
            break;
        }

        return true;
    }

    /** Whether an event came from a gamepad or joystick, not a keyboard. */
    static boolean fromPad(int source) {
        return (source & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
            || (source & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK;
    }

    // docs says getCharacters are deprecated
    // but somehow on non-latyn input all keyCode and all the relevant fields in the KeyEvent are zeros
    // and only getCharacters has some usefull data
    @SuppressWarnings("deprecation")
    @Override
    public boolean onKey(View v, int keyCode, KeyEvent event) {
        int action = event.getAction();

        // Volume, media and headset keys belong to the system.
        if (isSystemKey(keyCode)) {
            return false;
        }

        // Pad buttons (and a pad's d-pad) go to the game's bridge. Swallowing
        // them also stops Android turning the B button into "back". A pad
        // button the game does not use is swallowed too, rather than typed
        // as a keyboard key - except Back, which some pads send for Select.
        if (fromPad(event.getSource()) || KeyEvent.isGamepadButton(keyCode)) {
            if (action == KeyEvent.ACTION_DOWN || action == KeyEvent.ACTION_UP) {
                boolean fresh = event.getRepeatCount() == 0 || action == KeyEvent.ACTION_UP;
                if (fresh && QuadNative.padButton(keyCode, action == KeyEvent.ACTION_DOWN)) {
                    return true;
                }
            }
            if (keyCode != KeyEvent.KEYCODE_BACK) {
                return true;
            }
        }

        if (action == KeyEvent.ACTION_DOWN && keyCode != 0) {
            QuadNative.surfaceOnKeyDown(keyCode);
        }

        if (action == KeyEvent.ACTION_UP && keyCode != 0) {
            QuadNative.surfaceOnKeyUp(keyCode);
        }

        if (action == KeyEvent.ACTION_UP || action == KeyEvent.ACTION_MULTIPLE) {
            int character = event.getUnicodeChar();
            if (character == 0) {
                String characters = event.getCharacters();
                if (characters != null && !characters.isEmpty()) {
                    character = characters.charAt(0);
                }
            }

            if (character != 0) {
                QuadNative.surfaceOnCharacter(character);
            }
        }

        return true;
    }

    /** Keys the system acts on, which the game must let through. */
    private static boolean isSystemKey(int keyCode) {
        switch (keyCode) {
        case KeyEvent.KEYCODE_VOLUME_UP:
        case KeyEvent.KEYCODE_VOLUME_DOWN:
        case KeyEvent.KEYCODE_VOLUME_MUTE:
        case KeyEvent.KEYCODE_MUTE:
        case KeyEvent.KEYCODE_HEADSETHOOK:
        case KeyEvent.KEYCODE_MEDIA_PLAY:
        case KeyEvent.KEYCODE_MEDIA_PAUSE:
        case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
        case KeyEvent.KEYCODE_MEDIA_STOP:
        case KeyEvent.KEYCODE_MEDIA_NEXT:
        case KeyEvent.KEYCODE_MEDIA_PREVIOUS:
        case KeyEvent.KEYCODE_MEDIA_REWIND:
        case KeyEvent.KEYCODE_MEDIA_FAST_FORWARD:
        case KeyEvent.KEYCODE_CAMERA:
        case KeyEvent.KEYCODE_POWER:
            return true;
        default:
            return false;
        }
    }

    /** Larger of two axes: pads report triggers as either pair. */
    private static float either(MotionEvent event, int a, int b) {
        return Math.max(event.getAxisValue(a), event.getAxisValue(b));
    }

    @Override
    public boolean onGenericMotionEvent(MotionEvent event) {
        if (fromPad(event.getSource()) && event.getActionMasked() == MotionEvent.ACTION_MOVE) {
            QuadNative.padAxes(
                event.getAxisValue(MotionEvent.AXIS_X),
                event.getAxisValue(MotionEvent.AXIS_Y),
                event.getAxisValue(MotionEvent.AXIS_Z),
                event.getAxisValue(MotionEvent.AXIS_RZ),
                either(event, MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_BRAKE),
                either(event, MotionEvent.AXIS_RTRIGGER, MotionEvent.AXIS_GAS),
                event.getAxisValue(MotionEvent.AXIS_HAT_X),
                event.getAxisValue(MotionEvent.AXIS_HAT_Y));
            return true;
        }
        return super.onGenericMotionEvent(event);
    }

    // There is an Android bug when screen is in landscape,
    // the keyboard inset height is reported as 0.
    // This code is a workaround which fixes the bug.
    // See https://groups.google.com/g/android-developers/c/50XcWooqk7I
    // For some reason it only works if placed here and not in the parent layout.
    @Override
    public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
        InputConnection connection = super.onCreateInputConnection(outAttrs);
        outAttrs.imeOptions |= EditorInfo.IME_FLAG_NO_FULLSCREEN;
        return connection;
    }

    public Surface getNativeSurface() {
        return getHolder().getSurface();
    }
}

class ResizingLayout
    extends
        LinearLayout
    implements
        View.OnApplyWindowInsetsListener {

    public ResizingLayout(MainActivity activity){
        super(activity);
        // When viewing in landscape mode with keyboard shown, there are
        // gaps on both sides so we fill the negative space with black.
        setBackgroundColor(Color.BLACK);
        setOnApplyWindowInsetsListener(this);
    }

    @Override
    public WindowInsets onApplyWindowInsets(View v, WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            Insets imeInsets = insets.getInsets(WindowInsets.Type.ime());
            Insets sysInsets = insets.getInsets(WindowInsets.Type.systemBars());

            // When IME is visible then we dont need bottom inset
            int bottomPadding = sysInsets.bottom;
            if (imeInsets.bottom > 0) {
                bottomPadding = imeInsets.bottom;
            }

            v.setPadding(sysInsets.left, sysInsets.top, sysInsets.right, bottomPadding);
        }
        return insets;
    }
}

public class MainActivity extends Activity implements InputManager.InputDeviceListener {
    private QuadSurface view;
    private InputManager inputManager;
    private DisplayManager displayManager;

    private final DisplayManager.DisplayListener displayListener = new DisplayManager.DisplayListener() {
        @Override public void onDisplayAdded(int displayId) { SkyScreen.sync(MainActivity.this); }
        @Override public void onDisplayRemoved(int displayId) { SkyScreen.sync(MainActivity.this); }
        @Override public void onDisplayChanged(int displayId) { SkyScreen.sync(MainActivity.this); }
    };

    static {
        System.loadLibrary("buggymadness");
    }

    @Override
    public void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        this.requestWindowFeature(Window.FEATURE_NO_TITLE);
        getWindow().addFlags(LayoutParams.FLAG_KEEP_SCREEN_ON);

        view = new QuadSurface(this);
        // Put it inside a parent layout which can resize it using padding
        ResizingLayout layout = new ResizingLayout(this);
        layout.addView(view);
        setContentView(layout);

        QuadNative.activityOnCreate(this);

        inputManager = (InputManager) getSystemService(Context.INPUT_SERVICE);
        inputManager.registerInputDeviceListener(this, null);
        reportPads();

        displayManager = (DisplayManager) getSystemService(Context.DISPLAY_SERVICE);
        displayManager.registerDisplayListener(displayListener, null);

        // From Android 13 the system handles Back itself and, for an app
        // targeting it, just finishes the activity - the key never reaches the
        // view. Taking it here hands it to the game as the Back key, which
        // pauses a race and backs out of menus like Escape.
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::sendBack);
        }
    }

    /** Presses and releases Back in the game. */
    private void sendBack() {
        QuadNative.surfaceOnKeyDown(KeyEvent.KEYCODE_BACK);
        QuadNative.surfaceOnKeyUp(KeyEvent.KEYCODE_BACK);
    }

    // Before Android 13 Back arrives here instead.
    @SuppressWarnings("deprecation")
    @Override
    public void onBackPressed() {
        sendBack();
    }

    /** Tells the game whether any gamepad is attached. */
    private void reportPads() {
        boolean any = false;
        for (int id : InputDevice.getDeviceIds()) {
            InputDevice device = InputDevice.getDevice(id);
            if (device != null && !device.isVirtual() && QuadSurface.fromPad(device.getSources())) {
                any = true;
            }
        }
        QuadNative.padConnected(any);
    }

    @Override
    public void onInputDeviceAdded(int deviceId) { reportPads(); }

    @Override
    public void onInputDeviceRemoved(int deviceId) { reportPads(); }

    @Override
    public void onInputDeviceChanged(int deviceId) { reportPads(); }

    @Override
    protected void onResume() {
        super.onResume();
        QuadNative.activityOnResume();
        reportPads();
        SkyScreen.resume(this);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        // Swiping the bars in shows them again; hide them once the game is back.
        if (hasFocus) {
            setFullScreen(true);
        }
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        inputManager.unregisterInputDeviceListener(this);
        displayManager.unregisterDisplayListener(displayListener);
        QuadNative.activityOnDestroy();
    }

    @Override
    protected void onPause() {
        super.onPause();
        SkyScreen.pause();
        QuadNative.activityOnPause();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
    }

    @SuppressWarnings("deprecation")
    public void setFullScreen(final boolean fullscreen) {
        runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    View decorView = getWindow().getDecorView();

                    if (fullscreen) {
                        getWindow().setFlags(LayoutParams.FLAG_LAYOUT_NO_LIMITS, LayoutParams.FLAG_LAYOUT_NO_LIMITS);
                        if (Build.VERSION.SDK_INT >= 28) {
                            getWindow().getAttributes().layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                        }
                        if (Build.VERSION.SDK_INT >= 30) {
                            getWindow().setDecorFitsSystemWindows(false);
                            WindowInsetsController controller = getWindow().getInsetsController();
                            if (controller != null) {
                                controller.hide(WindowInsets.Type.systemBars());
                                controller.setSystemBarsBehavior(
                                    WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                            }
                        } else {
                            int uiOptions = View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
                            decorView.setSystemUiVisibility(uiOptions);
                        }
                    }
                    else {
                        if (Build.VERSION.SDK_INT >= 30) {
                            getWindow().setDecorFitsSystemWindows(true);
                        } else {
                          decorView.setSystemUiVisibility(0);
                        }
                    }
                }
            });
    }

    public void showKeyboard(final boolean show) {
        runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
                    if (show) {
                        imm.showSoftInput(view, 0);
                    } else {
                        imm.hideSoftInputFromWindow(view.getWindowToken(), 0);
                    }
                }
            });
    }

    public String getClipboardText() {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (!clipboard.hasPrimaryClip())
            return null;
        ClipData primaryClip = clipboard.getPrimaryClip();
        if (primaryClip == null || primaryClip.getItemCount() < 1)
            return null;
        CharSequence clipData = primaryClip.getItemAt(0).getText();
        return clipData == null ? null : clipData.toString();
    }

    public void setClipboardText(String text) {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        clipboard.setPrimaryClip(ClipData.newPlainText("label", text));
    }
}
