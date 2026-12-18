package app.chi;

import android.app.Activity;
import android.app.DownloadManager;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageInstaller;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.FileUtils;
import android.os.SystemClock;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.CookieManager;
import android.webkit.URLUtil;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URI;
import java.util.List;
import java.util.Scanner;

public final class Main extends Activity {
    private static final String HOME = Host.URL;
    private static final String HOST = Uri.parse(HOME).getHost();
    private static final String[] TABS = {"", "activity", "inbox", "search"};
    private static final String[] NAMES = {"Home", "Activity", "Inbox", "Search"};
    private static final int[] ICONS = {R.drawable.tab_home, R.drawable.tab_activity, R.drawable.tab_inbox, R.drawable.tab_search};
    private static final Typeface MEDIUM = Typeface.create("sans-serif-medium", Typeface.NORMAL);
    private static final String INSTALLED = "app.chi.INSTALLED";
    private static final List<String> RESERVED = List.of("agents", "api", "login", "logout", "orgs", "invite", "sso", "callback", "mcp", "authorize", "token", "register");

    private final ImageView[] icons = new ImageView[TABS.length];
    private final TextView[] names = new TextView[TABS.length];
    private WebView web;
    private ProgressBar progress;
    private LinearLayout offline;
    private boolean failed;
    private boolean loaded;
    private LinearLayout dock;
    private View unread;
    private ValueCallback<Uri[]> picked;
    private String slug;
    private boolean typing;
    private volatile int update = -1;
    private Intent confirm;
    private boolean started;
    private TextView ready;
    private final BroadcastReceiver installed = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            if (status != PackageInstaller.STATUS_SUCCESS && status != PackageInstaller.STATUS_PENDING_USER_ACTION
                    && status != PackageInstaller.STATUS_FAILURE_ABORTED) {
                Toast.makeText(context, "Update failed: " + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE), Toast.LENGTH_LONG).show();
            }
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);
                if (started) {
                    showConfirm();
                }
            }
        }
    };

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        web = new Page(this);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setUserAgentString(settings.getUserAgentString() + " chi-app");
        web.setBackgroundColor(getColor(R.color.bg));
        web.setWebViewClient(new Pages());
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onProgressChanged(WebView view, int value) {
                loaded |= value == 100;
                progress.setProgress(value);
                progress.setVisibility(value < 100 ? View.VISIBLE : View.GONE);
            }

            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
                Intent pick = params.createIntent();
                if (pick.getType() == null || !pick.getType().contains("/")) {
                    pick.setType("*/*");
                }
                try {
                    startActivityForResult(pick, 0);
                } catch (ActivityNotFoundException missing) {
                    Toast.makeText(Main.this, "No app can pick files", Toast.LENGTH_SHORT).show();
                    return false;
                }
                picked = callback;
                return true;
            }
        });
        web.setDownloadListener((url, agent, disposition, mime, length) -> download(url, agent, disposition, mime));

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setProgressTintList(ColorStateList.valueOf(getColor(R.color.accent)));
        progress.setProgressBackgroundTintList(ColorStateList.valueOf(0));
        progress.setVisibility(View.GONE);
        offline = offline();

        FrameLayout stage = new FrameLayout(this);
        stage.addView(web, new FrameLayout.LayoutParams(-1, -1));
        stage.addView(offline, new FrameLayout.LayoutParams(-1, -1));
        stage.addView(progress, new FrameLayout.LayoutParams(-1, dp(3), Gravity.TOP));

        LinearLayout bar = new LinearLayout(this);
        for (int i = 0; i < TABS.length; i++) {
            bar.addView(tab(i), new LinearLayout.LayoutParams(0, dp(56), 1));
        }
        View line = new View(this);
        line.setBackgroundColor(getColor(R.color.line));
        dock = new LinearLayout(this);
        dock.setVisibility(View.GONE);
        dock.setOrientation(LinearLayout.VERTICAL);
        dock.addView(line, new LinearLayout.LayoutParams(-1, dp(1)));
        dock.addView(bar, new LinearLayout.LayoutParams(-1, -2));

        ready = text("Update ready. Tap to install", 14, MEDIUM, R.color.ink);
        ready.setBackgroundColor(getColor(R.color.surface));
        ready.setVisibility(View.GONE);
        ready.setOnClickListener(v -> install());

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(getColor(R.color.bg));
        root.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));
        root.addView(ready, new LinearLayout.LayoutParams(-1, dp(44)));
        root.addView(dock, new LinearLayout.LayoutParams(-1, -2));
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            android.graphics.Insets box = insets.getSystemWindowInsets();
            typing = box.bottom > dp(120);
            if (Build.VERSION.SDK_INT >= 30) {
                box = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                typing = insets.isVisible(WindowInsets.Type.ime());
            }
            view.setPadding(box.left, box.top, box.right, box.bottom);
            showBar();
            return insets.consumeSystemWindowInsets();
        });
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
        } else {
            root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
        setContentView(root);
        long limit = SystemClock.uptimeMillis() + 2000;
        root.getViewTreeObserver().addOnPreDrawListener(() -> loaded || SystemClock.uptimeMillis() > limit);
        root.postDelayed(root::invalidate, 2000);
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        }

        if (state == null || web.restoreState(state) == null) {
            String last = getPreferences(MODE_PRIVATE).getString("last", HOME);
            List<String> saved = Uri.parse(last).getPathSegments();
            web.loadUrl(saved.isEmpty() || RESERVED.contains(saved.get(0)) ? HOME : last);
        }
        registerReceiver(installed, new IntentFilter(INSTALLED), INSTALLED, null, RECEIVER_NOT_EXPORTED);
        new Thread(this::fetchUpdate).start();
    }

    @Override
    protected void onStart() {
        super.onStart();
        started = true;
        showConfirm();
    }

    @Override
    protected void onStop() {
        super.onStop();
        started = false;
        install();
    }

    @Override
    public void onBackPressed() {
        back();
    }

    private void back() {
        web.evaluateJavascript("typeof dismiss==='function'&&dismiss()", closed -> {
            if (Boolean.parseBoolean(closed)) {
                return;
            }
            if (web.canGoBack()) {
                web.goBack();
            } else {
                moveTaskToBack(true);
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (picked != null) {
            picked.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result, data));
            picked = null;
        }
    }

    private void showConfirm() {
        if (confirm != null) {
            startActivity(confirm);
            confirm = null;
        }
    }

    private void install() {
        ready.setVisibility(View.GONE);
        if (update < 0) {
            return;
        }
        Intent done = new Intent(INSTALLED).setPackage(getPackageName());
        PendingIntent result = PendingIntent.getBroadcast(this, 0, done, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        try (PackageInstaller.Session session = getPackageManager().getPackageInstaller().openSession(update)) {
            session.commit(result.getIntentSender());
        } catch (IOException | RuntimeException gone) {
            Toast.makeText(this, "Update failed", Toast.LENGTH_SHORT).show();
        }
        update = -1;
    }

    @Override
    protected void onDestroy() {
        unregisterReceiver(installed);
        super.onDestroy();
    }

    private void fetchUpdate() {
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        installer.getMySessions().forEach(stale -> installer.abandonSession(stale.getSessionId()));
        int id = -1;
        try {
            long own = getPackageManager().getPackageInfo(getPackageName(), 0).getLongVersionCode();
            long latest;
            try (Scanner in = new Scanner(URI.create(HOME + "/app.version").toURL().openStream())) {
                latest = in.nextLong();
            }
            if (latest <= own) {
                return;
            }
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(getPackageName());
            if (Build.VERSION.SDK_INT >= 31) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
            }
            id = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(id);
                    InputStream in = URI.create(HOME + "/app.apk?v=" + latest).toURL().openStream();
                    OutputStream out = session.openWrite("chi.apk", 0, -1)) {
                FileUtils.copy(in, out);
                session.fsync(out);
            }
            update = id;
            runOnUiThread(() -> ready.setVisibility(View.VISIBLE));
        } catch (Exception offline) {
            if (id >= 0) {
                installer.abandonSession(id);
            }
        }
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        web.saveState(state);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private TextView text(String value, int size, Typeface face, int color) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(size);
        view.setTypeface(face);
        view.setTextColor(getColor(color));
        view.setGravity(Gravity.CENTER);
        return view;
    }

    private GradientDrawable shape(int radius, int color) {
        GradientDrawable shape = new GradientDrawable();
        shape.setCornerRadius(dp(radius));
        shape.setColor(getColor(color));
        return shape;
    }

    private LinearLayout offline() {
        ImageView glyph = new ImageView(this);
        glyph.setImageResource(R.drawable.offline);
        glyph.setImageTintList(ColorStateList.valueOf(getColor(R.color.muted)));
        TextView retry = text("Try again", 15, MEDIUM, R.color.ink);
        retry.setBackground(shape(8, R.color.surface));
        retry.setOnClickListener(v -> web.reload());

        LinearLayout view = new LinearLayout(this);
        view.setOrientation(LinearLayout.VERTICAL);
        view.setGravity(Gravity.CENTER);
        view.setBackgroundColor(getColor(R.color.bg));
        view.setClickable(true);
        view.setVisibility(View.GONE);
        view.addView(glyph, new LinearLayout.LayoutParams(dp(32), dp(32)));
        TextView title = text("Can't reach chi", 17, MEDIUM, R.color.ink);
        title.setPadding(0, dp(16), 0, dp(4));
        view.addView(title);
        view.addView(text("Check your connection, then try again.", 14, Typeface.DEFAULT, R.color.muted));
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(128), dp(48));
        place.topMargin = dp(24);
        view.addView(retry, place);
        return view;
    }

    private View tab(int index) {
        ImageView glyph = new ImageView(this);
        glyph.setImageResource(ICONS[index]);
        glyph.setImageTintList(ColorStateList.valueOf(getColor(R.color.muted)));
        TextView name = text(NAMES[index], 12, MEDIUM, R.color.muted);
        icons[index] = glyph;
        names[index] = name;

        TypedValue ripple = new TypedValue();
        getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, ripple, true);

        FrameLayout icon = new FrameLayout(this);
        icon.addView(glyph, new FrameLayout.LayoutParams(-1, -1));
        if (TABS[index].equals("inbox")) {
            unread = new View(this);
            unread.setBackground(shape(4, R.color.accent));
            unread.setVisibility(View.GONE);
            icon.addView(unread, new FrameLayout.LayoutParams(dp(8), dp(8), Gravity.TOP | Gravity.END));
        }

        LinearLayout tab = new LinearLayout(this);
        tab.setOrientation(LinearLayout.VERTICAL);
        tab.setGravity(Gravity.CENTER);
        tab.addView(icon, new LinearLayout.LayoutParams(dp(24), dp(24)));
        tab.addView(name);
        tab.setContentDescription(NAMES[index]);
        tab.setBackgroundResource(ripple.resourceId);
        tab.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
            String url = HOME + "/" + slug + "/" + TABS[index];
            if (url.equals(web.getUrl()) && web.getScrollY() > 0) {
                web.evaluateJavascript("scrollTo({top:0,behavior:'smooth'})", null);
            } else {
                select(index);
                web.loadUrl(url);
            }
        });
        return tab;
    }

    private void select(int index) {
        for (int i = 0; i < TABS.length; i++) {
            boolean active = i == index;
            icons[i].setImageTintList(ColorStateList.valueOf(getColor(active ? R.color.accent : R.color.muted)));
            names[i].setTextColor(getColor(active ? R.color.ink : R.color.muted));
            ((View) names[i].getParent()).setSelected(active);
        }
    }

    private void showBar() {
        dock.setVisibility(slug != null && !typing ? View.VISIBLE : View.GONE);
    }

    private void sync(String url) {
        Uri uri = Uri.parse(url);
        List<String> path = uri.getPathSegments();
        boolean org = HOST.equals(uri.getHost()) && !path.isEmpty() && !RESERVED.contains(path.get(0));
        slug = org ? path.get(0) : null;
        if (org) {
            getPreferences(MODE_PRIVATE).edit().putString("last", url).apply();
        }
        String section = org && path.size() > 1 ? path.get(1) : "";
        select(List.of(TABS).indexOf(section));
        showBar();
    }

    private void download(String url, String agent, String disposition, String mime) {
        String name = URLUtil.guessFileName(url, disposition, mime);
        String cookie = CookieManager.getInstance().getCookie(url);
        DownloadManager.Request request = new DownloadManager.Request(Uri.parse(url));
        request.addRequestHeader("User-Agent", agent);
        if (cookie != null) {
            request.addRequestHeader("Cookie", cookie);
        }
        request.setTitle(name);
        request.setMimeType(mime);
        request.setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED);
        request.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name);
        getSystemService(DownloadManager.class).enqueue(request);
        Toast.makeText(this, "Downloading " + name, Toast.LENGTH_SHORT).show();
    }

    private final class Page extends WebView {
        private float start;
        private float y;
        private boolean pulling;

        Page(Context context) {
            super(context);
        }

        @Override
        protected void onOverScrolled(int x, int top, boolean clampedX, boolean clampedY) {
            super.onOverScrolled(x, top, clampedX, clampedY);
            if (clampedY && top == 0 && !pulling) {
                pulling = true;
                start = y;
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent event) {
            y = event.getY();
            int pulled = pulling ? Math.round((y - start) * 100 / dp(120)) : 0;
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN -> pulling = false;
                case MotionEvent.ACTION_MOVE -> {
                    if (pulling) {
                        progress.setProgress(pulled);
                        progress.setVisibility(pulled > 0 ? View.VISIBLE : View.GONE);
                    }
                }
                case MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pulling) {
                        progress.setVisibility(View.GONE);
                    }
                    if (pulled >= 100 && event.getActionMasked() == MotionEvent.ACTION_UP) {
                        performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
                        reload();
                    }
                    pulling = false;
                }
                default -> {
                }
            }
            return super.onTouchEvent(event);
        }
    }

    private final class Pages extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            String scheme = request.getUrl().getScheme();
            String from = view.getUrl();
            boolean leaves = from != null && HOST.equals(Uri.parse(from).getHost())
                    && !HOST.equals(request.getUrl().getHost()) && !request.isRedirect();
            if (("https".equals(scheme) || "http".equals(scheme)) && !leaves) {
                return false;
            }
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, request.getUrl()));
            } catch (RuntimeException missing) {
                Toast.makeText(Main.this, "No app opens " + scheme + " links", Toast.LENGTH_SHORT).show();
            }
            return true;
        }

        @Override
        public void onPageStarted(WebView view, String url, Bitmap icon) {
            failed = false;
        }

        @Override
        public void onPageFinished(WebView view, String url) {
            if (!failed) {
                offline.setVisibility(View.GONE);
            }
            view.evaluateJavascript("document.getElementById('unread')?.textContent", count -> {
                if (!count.equals("null")) {
                    unread.setVisibility(count.equals("\"\"") ? View.GONE : View.VISIBLE);
                }
            });
        }

        @Override
        public void doUpdateVisitedHistory(WebView view, String url, boolean reload) {
            sync(url);
        }

        @Override
        public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) {
                failed = true;
                offline.setVisibility(View.VISIBLE);
            }
        }
    }
}
