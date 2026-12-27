package io.github.twonet.ecnanib

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Insets
import android.net.Uri
import android.os.Build
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.InputMethodManager
import android.widget.TextView
import android.widget.Toast

/** What the screens share. */
object Screen {
    /**
     * Goes to the screen that what [Store] keeps leads to: the address of a service while
     * there is none, the sign-in while there is no session, and the dashboard. No screen
     * decides this for itself, and none of those that were open is returned to.
     */
    fun start(from: Activity, notice: String? = null) {
        val store = Store(from)
        val next = when {
            store.server == null -> ServerActivity::class.java
            !store.signedIn -> SignInActivity::class.java
            else -> DashboardActivity::class.java
        }
        from.startActivity(Intent(from, next).putExtra(NOTICE, notice))
        from.finishAffinity()
    }

    /** What a screen is to say first, of how the one before it ended. */
    const val NOTICE = "notice"

    /**
     * Keeps [content] clear of the system's bars, the cutout of the display and the keyboard.
     * A window is drawn from edge to edge, behind them.
     */
    fun keepClear(content: View) {
        val (left, top) = content.paddingLeft to content.paddingTop
        val (right, bottom) = content.paddingRight to content.paddingBottom
        content.setOnApplyWindowInsetsListener { view, insets ->
            val covered = covered(insets)
            view.setPadding(
                left + covered.left,
                top + covered.top,
                right + covered.right,
                bottom + covered.bottom,
            )
            insets
        }
    }

    private fun covered(insets: WindowInsets): Insets {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val all = WindowInsets.Type.systemBars() or
                WindowInsets.Type.displayCutout() or
                WindowInsets.Type.ime()
            return insets.getInsets(all)
        }
        // Android 10 tells the same in one piece.
        @Suppress("DEPRECATION")
        return insets.systemWindowInsets
    }

    /** Puts the keyboard away, as a form does once it is sent. */
    fun putKeyboardAway(screen: Activity) {
        val keyboard = screen.getSystemService(InputMethodManager::class.java)
        keyboard.hideSoftInputFromWindow(screen.window.decorView.windowToken, 0)
    }

    /** Opens [path] of the web interface at [server] in the browser. */
    fun browse(from: Activity, server: ServerAddress, path: String) {
        try {
            from.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(server.at(path))))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(from, R.string.no_browser, Toast.LENGTH_LONG).show()
        }
    }
}

/** The text of a screen, or of a part of one, that is named [id]. */
internal fun View.text(id: Int): TextView = findViewById(id)

/** How a part of a screen is shown that is there only while [visible]: or it takes no room. */
internal fun visibleIf(visible: Boolean): Int = if (visible) View.VISIBLE else View.GONE
