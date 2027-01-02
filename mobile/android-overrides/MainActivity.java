package id.bitstract.app;

import android.app.Dialog;
import android.os.Bundle;
import android.os.Message;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebChromeClient;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import com.getcapacitor.BridgeActivity;

/**
 * MainActivity BitStract.
 *
 * Perbedaan dari bawaan Capacitor: WebView utama diizinkan membuka jendela popup
 * (window.open). Ini dipakai tombol login Internet Identity: SDK ICP membuka
 * identity.ic0.app sebagai popup, lalu setelah selesai memanggil window.close()
 * dan mengirim pesan balik ke halaman utama. Tanpa dukungan multi-window,
 * WebView akan mengganti halaman utama dengan halaman Internet Identity dan login
 * tidak pernah selesai.
 */
public class MainActivity extends BridgeActivity {

    @Override
    public void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        final WebView main = getBridge().getWebView();
        main.getSettings().setJavaScriptCanOpenWindowsAutomatically(true);
        main.getSettings().setSupportMultipleWindows(true);

        main.setWebChromeClient(new com.getcapacitor.BridgeWebChromeClient(getBridge()) {
            @Override
            public boolean onCreateWindow(WebView view, boolean isDialog, boolean isUserGesture, Message resultMsg) {
                final Dialog dialog = new Dialog(MainActivity.this);
                final WebView popup = new WebView(MainActivity.this);

                popup.getSettings().setJavaScriptEnabled(true);
                popup.getSettings().setDomStorageEnabled(true);
                popup.getSettings().setJavaScriptCanOpenWindowsAutomatically(true);
                popup.getSettings().setSupportMultipleWindows(false);
                popup.getSettings().setMediaPlaybackRequiresUserGesture(false);
                popup.setBackgroundColor(0xFF14120F);
                CookieManager.getInstance().setAcceptCookie(true);
                CookieManager.getInstance().setAcceptThirdPartyCookies(popup, true);

                popup.setWebViewClient(new WebViewClient());
                // Internet Identity memanggil window.close() setelah login selesai.
                popup.setWebChromeClient(new WebChromeClient() {
                    @Override
                    public void onCloseWindow(WebView window) {
                        try {
                            dialog.dismiss();
                        } catch (Exception ignored) {
                            // dialog sudah tertutup
                        }
                    }
                });

                FrameLayout layout = new FrameLayout(MainActivity.this);
                layout.addView(
                    popup,
                    new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.MATCH_PARENT
                    )
                );
                dialog.setContentView(layout);
                dialog.setOnDismissListener(d -> {
                    try {
                        popup.destroy();
                    } catch (Exception ignored) {
                        // abaikan
                    }
                });
                dialog.show();

                WebView.WebViewTransport transport = (WebView.WebViewTransport) resultMsg.obj;
                transport.setWebView(popup);
                resultMsg.sendToTarget();
                return true;
            }
        });
    }
}
