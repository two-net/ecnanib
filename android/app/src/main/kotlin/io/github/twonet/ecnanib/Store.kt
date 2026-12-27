package io.github.twonet.ecnanib

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * What the app remembers: the service that it reaches (APP-002), and the session that its user
 * signed in to (APP-004). It holds no password and no key of an exchange or of an AI provider.
 *
 * The token of the session is kept under AES-GCM with a key that the keystore of the device
 * holds and never gives out (APP-006). Nothing of the app is backed up or moved to another
 * device, and the key would not go along if it were: a token that cannot be read is no session.
 */
class Store(context: Context) {
    private val kept = context.getSharedPreferences("ecnanib", Context.MODE_PRIVATE)

    /** The service that the app reaches, once its user has named one. */
    val server: ServerAddress?
        get() = when (val read = ServerAddress.read(kept.getString(SERVER, null).orEmpty())) {
            is ServerAddress.Read.Is -> read.address
            else -> null
        }

    /** Whether a session is kept. Reading its token is slower: see [token]. */
    val signedIn: Boolean
        get() = kept.contains(TOKEN)

    /** Whose session is kept. */
    val email: String?
        get() = kept.getString(EMAIL, null)

    /**
     * Remembers [address]. The session of another service ends here: a token is sent to the
     * service that gave it, and to no other.
     */
    fun connect(address: ServerAddress) {
        if (address == server) return
        kept.edit().putString(SERVER, address.toString()).remove(TOKEN).remove(EMAIL).apply()
    }

    /** Keeps [session]. `false` where the keystore of the device takes no key. */
    fun signIn(session: Session): Boolean {
        val sealed = unlessRefused {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, key())
            cipher.iv + cipher.doFinal(session.token.toByteArray())
        } ?: return false
        kept.edit()
            .putString(TOKEN, Base64.encodeToString(sealed, Base64.NO_WRAP))
            .putString(EMAIL, session.email)
            .apply()
        return true
    }

    /**
     * The token of the session, or `null` without one. One that can no longer be read is
     * forgotten. The keystore may take its time: call this off the main thread.
     */
    fun token(): String? {
        val sealed = kept.getString(TOKEN, null) ?: return null
        val token = unlessRefused {
            val bytes = Base64.decode(sealed, Base64.NO_WRAP)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, NONCE_BYTES))
            String(cipher.doFinal(bytes, NONCE_BYTES, bytes.size - NONCE_BYTES))
        }
        if (token == null) signOut()
        return token
    }

    /** Forgets the session. The service stays. */
    fun signOut() {
        kept.edit().remove(TOKEN).remove(EMAIL).apply()
    }

    /**
     * What [work] returns, or `null` where the keystore or the cipher refuses: a key that is
     * gone, a text that was not sealed with it, or a keystore that fails, which it tells with a
     * [ProviderException].
     */
    private inline fun <T> unlessRefused(work: () -> T): T? = try {
        work()
    } catch (_: GeneralSecurityException) {
        null
    } catch (_: ProviderException) {
        null
    } catch (_: IOException) {
        null
    } catch (_: IllegalArgumentException) {
        null
    }

    /** The key of the app in the keystore of the device, made at its first use. */
    private fun key(): SecretKey {
        val keystore = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (keystore.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(ALIAS, purposes)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE).run {
            init(spec)
            generateKey()
        }
    }

    private companion object {
        const val SERVER = "server"
        const val TOKEN = "token"
        const val EMAIL = "email"
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "session"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val NONCE_BYTES = 12
        const val TAG_BITS = 128
    }
}
