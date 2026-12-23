package io.github.kyleraykbs.kubecord

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The saved login, encrypted with a key that never leaves the phone's
 * Keystore. Nothing here is ever logged.
 */
class TokenStore(context: Context) {
    class Saved(val token: String, val name: String?)

    private val store = context.getSharedPreferences("login", Context.MODE_PRIVATE)

    /** Whether there is a login, without opening it. */
    val saved: Boolean get() = store.contains("token")

    fun save(token: String, name: String?) {
        val cipher = Cipher.getInstance(TRANSFORMATION).apply { init(Cipher.ENCRYPT_MODE, key()) }
        val sealed = cipher.iv + cipher.doFinal(token.toByteArray())
        store.edit {
            putString("token", Base64.encodeToString(sealed, Base64.NO_WRAP))
            putString("name", name)
        }
    }

    /** The login, or nothing when there is none or its key is gone. */
    fun load(): Saved? {
        val sealed = store.getString("token", null) ?: return null
        return runCatching {
            val bytes = Base64.decode(sealed, Base64.NO_WRAP)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES))
            Saved(String(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES)), store.getString("name", null))
        }.getOrElse {
            clear()
            null
        }
    }

    fun clear() = store.edit { clear() }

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
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "login"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
