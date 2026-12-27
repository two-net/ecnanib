package io.github.twonet.ecnanib

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.ProgressBar
import android.widget.TextView

/**
 * Signs in with the account of the web interface (APP-004). An account is made, and a forgotten
 * password reset, in the web interface: both show a recovery code once, and the first takes the
 * acceptance of the terms.
 *
 * The password goes from its field to the service and nowhere else: it is not kept, and the
 * field is emptied whatever the service answers.
 */
class SignInActivity : Activity() {
    private lateinit var store: Store
    private lateinit var server: ServerAddress
    private lateinit var email: EditText
    private lateinit var password: EditText
    private lateinit var signIn: Button
    private lateinit var waiting: ProgressBar
    private lateinit var error: TextView

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        store = Store(this)
        // Without a service there is nothing to sign in to.
        server = store.server ?: return Screen.start(this)
        setContentView(R.layout.sign_in)
        Screen.keepClear(findViewById(R.id.content))
        email = findViewById(R.id.email)
        password = findViewById(R.id.password)
        signIn = findViewById(R.id.sign_in)
        waiting = findViewById(R.id.waiting)
        error = findViewById(R.id.error)

        findViewById<TextView>(R.id.server).text = getString(R.string.sign_in_at, server.host)
        if (saved == null) intent.getStringExtra(Screen.NOTICE)?.let(::refuse)
        signIn.setOnClickListener { signIn() }
        password.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_DONE) signIn()
            action == EditorInfo.IME_ACTION_DONE
        }
        findViewById<View>(R.id.change_server).setOnClickListener {
            startActivity(Intent(this, ServerActivity::class.java))
        }
        findViewById<View>(R.id.sign_up).setOnClickListener {
            Screen.browse(this, server, "/sign-up")
        }
        findViewById<View>(R.id.reset_password).setOnClickListener {
            Screen.browse(this, server, "/reset-password")
        }
    }

    private fun signIn() {
        val (address, secret) = email.text.toString().trim() to password.text.toString()
        if (address.isEmpty() || secret.isEmpty()) return refuse(getString(R.string.sign_in_empty))
        Screen.putKeyboardAway(this)
        asking(true)
        // The session is kept where it was opened: the keystore of the device takes its time.
        val ask = {
            val answer = Api(server).signIn(address, secret)
            answer to (answer is Answer.Done && store.signIn(answer.value))
        }
        Work.run(this, ask) { (answer, kept) ->
            asking(false)
            password.text.clear()
            when (answer) {
                is Answer.Done ->
                    if (kept) Screen.start(this) else refuse(getString(R.string.sign_in_not_kept))
                is Answer.Refused -> refuse(answer.words)
                Answer.Unreachable -> refuse(getString(R.string.unreachable, server.host))
                Answer.SignedOut, Answer.NotUnderstood ->
                    refuse(getString(R.string.not_understood, server.host))
            }
        }
    }

    private fun asking(asking: Boolean) {
        signIn.isEnabled = !asking
        email.isEnabled = !asking
        password.isEnabled = !asking
        waiting.visibility = if (asking) View.VISIBLE else View.GONE
        if (asking) error.visibility = View.GONE
    }

    private fun refuse(words: String) {
        error.text = words
        error.visibility = View.VISIBLE
    }
}
