package io.github.kyleraykbs.kubecord

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import androidx.core.content.edit
import java.security.InvalidKeyException
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The saved logins, each encrypted on its own with a key that never leaves
 * the phone's Keystore. Nothing here is ever logged.
 */
class TokenStore(context: Context) {
    /** [account] is what the Rust side calls it. */
    class Saved(val account: String, val token: String, val name: String?)

    private val store = context.getSharedPreferences("login", Context.MODE_PRIVATE)

    /** The accounts with a login, without opening any. */
    val accounts: List<String>
        get() = store.all.keys.mapNotNull {
            // The one from before there could be several keeps its place.
            if (it == "token") FIRST else it.removePrefix("token.").takeIf { rest -> rest != it }
        }.sorted()

    /** Whether there is a login, without opening it. */
    val saved: Boolean get() = accounts.isNotEmpty()

    /** The account shown. */
    var front: String
        get() = store.getString("front", null)?.takeIf { it in accounts } ?: accounts.firstOrNull().orEmpty()
        set(account) = store.edit { putString("front", account) }

    fun name(account: String): String? = store.getString(place("name", account), null)

    fun save(account: String, token: String, name: String?) {
        val cipher = Cipher.getInstance(TRANSFORMATION).apply { init(Cipher.ENCRYPT_MODE, key()) }
        val sealed = cipher.iv + cipher.doFinal(token.toByteArray())
        store.edit {
            putString(place("token", account), Base64.encodeToString(sealed, Base64.NO_WRAP))
            putString(place("name", account), name)
            putString("front", account)
        }
    }

    /** The logins, the one shown first; without those that cannot be opened. */
    fun load(): List<Saved> = accounts.sortedByDescending { it == front }.mapNotNull(::open)

    private fun open(account: String): Saved? = runCatching {
        val bytes = Base64.decode(store.getString(place("token", account), null)!!, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES))
        Saved(account, String(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES)), name(account))
    }.getOrElse {
        // Kept when the Keystore only failed to answer: it may next time.
        if (it is AEADBadTagException || it is InvalidKeyException || it is IllegalArgumentException) remove(account)
        Log.w(Connection.TAG, "a saved login could not be opened: ${it.javaClass.simpleName}")
        null
    }

    fun remove(account: String) = store.edit {
        remove(place("token", account))
        remove(place("name", account))
    }

    private fun place(what: String, account: String) = if (account == FIRST) what else "$what.$account"

    private fun key(): SecretKey {
        val keys = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (keys.getKey(ALIAS, null) as? SecretKey)?.let { return it }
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
        /** As in `crates/kc-android/src/app/accounts.rs`. */
        const val FIRST = "main"
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "login"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
