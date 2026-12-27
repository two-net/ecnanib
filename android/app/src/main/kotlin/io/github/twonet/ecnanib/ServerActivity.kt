package io.github.twonet.ecnanib

import android.app.Activity
import android.os.Bundle
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.ProgressBar
import android.widget.TextView

/**
 * Asks for the address of the Ecnanib service that the user uses (APP-002). The address is
 * remembered only once an Ecnanib service has answered at it, so nothing else is ever sent a
 * password.
 */
class ServerActivity : Activity() {
    private lateinit var store: Store
    private lateinit var address: EditText
    private lateinit var connect: Button
    private lateinit var waiting: ProgressBar
    private lateinit var error: TextView

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        store = Store(this)
        setContentView(R.layout.server)
        Screen.keepClear(findViewById(R.id.content))
        address = findViewById(R.id.address)
        connect = findViewById(R.id.connect)
        waiting = findViewById(R.id.waiting)
        error = findViewById(R.id.error)

        if (saved == null) store.server?.let { address.setText(it.toString()) }
        connect.setOnClickListener { connect() }
        address.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_GO) connect()
            action == EditorInfo.IME_ACTION_GO
        }
    }

    private fun connect() {
        val read = when (val read = ServerAddress.read(address.text.toString())) {
            is ServerAddress.Read.Is -> read.address
            ServerAddress.Read.Empty -> return refuse(getString(R.string.server_empty))
            ServerAddress.Read.NotAnAddress -> return refuse(getString(R.string.server_not_an_address))
            ServerAddress.Read.NotOverHttps -> return refuse(getString(R.string.server_not_over_https))
        }
        Screen.putKeyboardAway(this)
        asking(true)
        Work.run(this, { Api(read).isEcnanib() }) { answer ->
            asking(false)
            when (answer) {
                is Answer.Done -> {
                    store.connect(read)
                    Screen.start(this)
                }
                Answer.Unreachable -> refuse(getString(R.string.server_unreachable, read.host))
                else -> refuse(getString(R.string.server_not_ecnanib, read.host))
            }
        }
    }

    private fun asking(asking: Boolean) {
        connect.isEnabled = !asking
        address.isEnabled = !asking
        waiting.visibility = if (asking) View.VISIBLE else View.GONE
        if (asking) error.visibility = View.GONE
    }

    private fun refuse(words: String) {
        error.text = words
        error.visibility = View.VISIBLE
    }
}
