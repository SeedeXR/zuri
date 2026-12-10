package com.seedexr.zuri.rn;

import android.util.Base64;
import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
import com.facebook.react.bridge.Arguments;
import com.facebook.react.bridge.ReactContext;
import com.facebook.react.bridge.WritableMap;
import com.facebook.react.module.annotations.ReactModule;
import com.facebook.react.uimanager.SimpleViewManager;
import com.facebook.react.uimanager.ThemedReactContext;
import com.facebook.react.uimanager.UIManagerHelper;
import com.facebook.react.uimanager.ViewManagerDelegate;
import com.facebook.react.uimanager.annotations.ReactProp;
import com.facebook.react.uimanager.events.Event;
import com.facebook.react.uimanager.events.EventDispatcher;
import com.facebook.react.viewmanagers.ZuriViewManagerDelegate;
import com.facebook.react.viewmanagers.ZuriViewManagerInterface;
import com.seedexr.zuri.ZuriFile;
import com.seedexr.zuri.ZuriImages;
import com.seedexr.zuri.ZuriInstance;
import com.seedexr.zuri.ZuriView;
import java.util.Collections;
import java.util.Map;

/** The Fabric component ZuriView (codegen's spec: src/ZuriViewNativeComponent.ts) on the Android library's view. */
@ReactModule(name = ZuriViewManager.NAME)
public final class ZuriViewManager extends SimpleViewManager<ZuriViewManager.Host> implements ZuriViewManagerInterface<ZuriViewManager.Host> {
    static final String NAME = "ZuriView";
    private final ViewManagerDelegate<Host> delegate = new ZuriViewManagerDelegate<>(this);

    /** The view, with its props kept: a new file or artboard is a new instance. */
    static final class Host extends ZuriView {
        String data = "";
        int artboard;
        ZuriInstance instance;
        /** Loaded (or tried: a file that is not one, an artboard not there) since the props changed. */
        boolean loaded;

        Host(ThemedReactContext context) {
            super(context);
        }

        void load() {
            close();
            loaded = true;
            ZuriFile file = null;
            try {
                file = ZuriImages.decode(new ZuriFile(Base64.decode(data, Base64.DEFAULT)));
                instance = new ZuriInstance(file, artboard);
            } catch (Exception e) {
                // (Not a file, or no such artboard: nothing shown, as a bad image would be.)
                if (file != null) {
                    file.close();
                }
            }
            setInstance(instance);
        }

        /** The instance shown, and its file, let go; loaded again when the props next change. */
        void close() {
            setInstance(null);
            if (instance != null) {
                instance.close();
                instance.file.close();
            }
            instance = null;
            loaded = false;
        }
    }

    /** The event a scene fires, by name: onZuriEvent. */
    static final class ZuriEvent extends Event<ZuriEvent> {
        private final String name;

        ZuriEvent(int surface, int view, String name) {
            super(surface, view);
            this.name = name;
        }

        @NonNull
        @Override
        public String getEventName() {
            return "topZuriEvent";
        }

        @Nullable
        @Override
        protected WritableMap getEventData() {
            WritableMap data = Arguments.createMap();
            data.putString("name", name);
            return data;
        }
    }

    @Override
    protected ViewManagerDelegate<Host> getDelegate() {
        return delegate;
    }

    @NonNull
    @Override
    public String getName() {
        return NAME;
    }

    @NonNull
    @Override
    protected Host createViewInstance(@NonNull ThemedReactContext context) {
        Host view = new Host(context);
        view.setListener(name -> {
            ReactContext react = (ReactContext) view.getContext();
            EventDispatcher dispatcher = UIManagerHelper.getEventDispatcherForReactTag(react, view.getId());
            if (dispatcher != null) {
                dispatcher.dispatchEvent(new ZuriEvent(UIManagerHelper.getSurfaceId(react), view.getId(), name));
            }
        });
        return view;
    }

    @Override
    protected void onAfterUpdateTransaction(@NonNull Host view) {
        super.onAfterUpdateTransaction(view);
        if (!view.loaded && !view.data.isEmpty()) {
            view.load();
        }
    }

    @Override
    public void onDropViewInstance(@NonNull Host view) {
        view.close();
        super.onDropViewInstance(view);
    }

    @Override
    @ReactProp(name = "data")
    public void setData(Host view, @Nullable String value) {
        String data = value == null ? "" : value;
        if (!data.equals(view.data)) {
            view.data = data;
            view.close();
        }
    }

    @Override
    @ReactProp(name = "artboard")
    public void setArtboard(Host view, int value) {
        if (value != view.artboard) {
            view.artboard = value;
            view.close();
        }
    }

    @Override
    @ReactProp(name = "layout")
    public void setLayout(Host view, int value) {
        view.setFit(value);
    }

    @Override
    public void fire(Host view, String name) {
        if (view.instance != null) view.instance.fire(name);
    }

    @Override
    public void setNumber(Host view, String name, double value) {
        if (view.instance != null) view.instance.setNumber(name, (float) value);
    }

    @Override
    public void setString(Host view, String name, String value) {
        if (view.instance != null) view.instance.setString(name, value);
    }

    @Override
    public void setColor(Host view, String name, int argb) {
        if (view.instance != null) view.instance.setColor(name, argb);
    }

    /** A pointer's event at (x, y) in the view's points (dp): in pixels, as the view's touches are. */
    @Override
    public void pointer(Host view, int kind, double x, double y) {
        if (view.instance == null) return;
        float density = view.getResources().getDisplayMetrics().density;
        view.instance.pointer(kind, (float) (x * density), (float) (y * density));
        view.invalidate();
    }

    @Nullable
    @Override
    public Map<String, Object> getExportedCustomDirectEventTypeConstants() {
        // (Not Map.of: Android has it from API 30, the library from 24.)
        return Collections.<String, Object>singletonMap("topZuriEvent", Collections.singletonMap("registrationName", "onZuriEvent"));
    }
}
