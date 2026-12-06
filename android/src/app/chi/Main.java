package app.chi;

import android.app.Activity;
import android.app.DownloadManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageInstaller;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.os.Environment;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.CookieManager;
import android.webkit.URLUtil;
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
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.List;

public final class Main extends Activity {
    private static final String HOME = Host.URL;
    private static final String HOST = Uri.parse(HOME).getHost();
    private static final String[] TABS = {"", "activity", "inbox", "search"};
    private static final String[] NAMES = {"home", "activity", "inbox", "search"};
    private static final int[] ICONS = {R.drawable.tab_home, R.drawable.tab_activity, R.drawable.tab_inbox, R.drawable.tab_search};
    private static final String INSTALLED = "app.chi.INSTALLED";
    private static final List<String> RESERVED = List.of("api", "login", "logout", "orgs", "invite", "sso", "callback");

    private final ImageView[] icons = new ImageView[TABS.length];
    private final TextView[] names = new TextView[TABS.length];
    private WebView web;
    private final OnBackInvokedCallback back = () -> web.goBack();
    private ProgressBar progress;
    private TextView offline;
    private LinearLayout dock;
    private String slug;
    private boolean backHooked;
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
                Toast.makeText(context, "update failed: " + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE), Toast.LENGTH_LONG).show();
            }
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
                if (started) {
                    showConfirm();
                }
            }
        }
    };

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        web = new WebView(this);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setUserAgentString(settings.getUserAgentString() + " chi-app");
        web.setBackgroundColor(getColor(R.color.bg));
        web.setWebViewClient(new Pages());
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onProgressChanged(WebView view, int value) {
                progress.setProgress(value);
                progress.setVisibility(value < 100 ? View.VISIBLE : View.GONE);
            }
        });
        web.setDownloadListener((url, agent, disposition, mime, length) -> download(url, agent, disposition, mime));

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setVisibility(View.GONE);

        offline = text("offline\n\ntap to retry", 16, Typeface.MONOSPACE, R.color.muted);
        offline.setBackgroundColor(getColor(R.color.bg));
        offline.setVisibility(View.GONE);
        offline.setOnClickListener(v -> {
            offline.setVisibility(View.GONE);
            web.reload();
        });

        FrameLayout stage = new FrameLayout(this);
        stage.addView(web, new FrameLayout.LayoutParams(-1, -1));
        stage.addView(progress, new FrameLayout.LayoutParams(-1, dp(3), Gravity.TOP));
        stage.addView(offline, new FrameLayout.LayoutParams(-1, -1));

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

        ready = text("update ready · tap to install", 13, Typeface.MONOSPACE, R.color.ink);
        ready.setBackgroundColor(getColor(R.color.surface));
        ready.setVisibility(View.GONE);
        ready.setOnClickListener(v -> install());

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(getColor(R.color.bg));
        root.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));
        root.addView(ready, new LinearLayout.LayoutParams(-1, dp(40)));
        root.addView(dock, new LinearLayout.LayoutParams(-1, -2));
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            int edges = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime();
            android.graphics.Insets box = insets.getInsets(edges);
            view.setPadding(box.left, box.top, box.right, box.bottom);
            typing = insets.isVisible(WindowInsets.Type.ime());
            showBar();
            return WindowInsets.CONSUMED;
        });
        setContentView(root);

        if (state == null || web.restoreState(state) == null) {
            web.loadUrl(getPreferences(MODE_PRIVATE).getString("last", HOME));
        }
        registerReceiver(installed, new IntentFilter(INSTALLED), RECEIVER_NOT_EXPORTED);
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
            Toast.makeText(this, "update failed", Toast.LENGTH_SHORT).show();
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
            String latest;
            try (InputStream in = URI.create(HOME + "/app.version").toURL().openStream()) {
                latest = new String(in.readAllBytes(), StandardCharsets.UTF_8).trim();
            }
            if (Long.parseLong(latest) <= own) {
                return;
            }
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(getPackageName());
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
            id = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(id);
                    InputStream in = URI.create(HOME + "/app.apk?v=" + latest).toURL().openStream();
                    OutputStream out = session.openWrite("chi.apk", 0, -1)) {
                in.transferTo(out);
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

    private View tab(int index) {
        ImageView glyph = new ImageView(this);
        glyph.setImageResource(ICONS[index]);
        glyph.setImageTintList(ColorStateList.valueOf(getColor(R.color.muted)));
        TextView name = text(NAMES[index], 12, Typeface.DEFAULT, R.color.muted);
        icons[index] = glyph;
        names[index] = name;

        TypedValue ripple = new TypedValue();
        getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, ripple, true);

        LinearLayout tab = new LinearLayout(this);
        tab.setOrientation(LinearLayout.VERTICAL);
        tab.setGravity(Gravity.CENTER);
        tab.addView(glyph, new LinearLayout.LayoutParams(dp(24), dp(24)));
        tab.addView(name);
        tab.setContentDescription(NAMES[index]);
        tab.setBackgroundResource(ripple.resourceId);
        tab.setOnClickListener(v -> web.loadUrl(HOME + "/" + slug + "/" + TABS[index]));
        return tab;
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
        for (int i = 0; i < TABS.length; i++) {
            boolean active = TABS[i].equals(section);
            icons[i].setImageTintList(ColorStateList.valueOf(getColor(active ? R.color.accent : R.color.muted)));
            names[i].setTextColor(getColor(active ? R.color.ink : R.color.muted));
        }
        showBar();

        OnBackInvokedDispatcher dispatcher = getOnBackInvokedDispatcher();
        if (web.canGoBack() != backHooked) {
            backHooked = !backHooked;
            if (backHooked) {
                dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, back);
            } else {
                dispatcher.unregisterOnBackInvokedCallback(back);
            }
        }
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
        Toast.makeText(this, "downloading " + name, Toast.LENGTH_SHORT).show();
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
                Toast.makeText(Main.this, "nothing opens " + scheme + " links", Toast.LENGTH_SHORT).show();
            }
            return true;
        }

        @Override
        public void onPageStarted(WebView view, String url, Bitmap icon) {
            offline.setVisibility(View.GONE);
        }

        @Override
        public void doUpdateVisitedHistory(WebView view, String url, boolean reload) {
            sync(url);
        }

        @Override
        public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) {
                offline.setVisibility(View.VISIBLE);
            }
        }
    }
}
