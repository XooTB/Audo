package dev.audo.audo

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private const val STORE = "AndroidKeyStore"
private const val NAME = "sync"
private const val IV = 12

/** Keeps the token of this phone in a file, sealed with a key that never leaves the system's key store. It may be slow. */
open class Vault(private val file: File) {
    protected open fun key(): SecretKey {
        val known = KeyStore.getInstance(STORE).apply { load(null) }.getKey(NAME, null)
        if (known != null) return known as SecretKey
        val spec =
            KeyGenParameterSpec.Builder(NAME, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply { init(spec) }.generateKey()
    }

    private fun cipher(mode: Int, iv: ByteArray? = null) =
        Cipher.getInstance("AES/GCM/NoPadding").apply { if (iv == null) init(mode, key()) else init(mode, key(), GCMParameterSpec(128, iv)) }

    /** False if the key store doesn't work, which happens on some phones. Then nothing is kept. */
    fun save(token: String): Boolean =
        runCatching {
            val cipher = cipher(Cipher.ENCRYPT_MODE)
            file.writeBytes(cipher.iv + cipher.doFinal(token.toByteArray()))
        }.onFailure { file.delete() }.isSuccess

    fun load(): String? =
        runCatching {
            val all = file.readBytes()
            String(cipher(Cipher.DECRYPT_MODE, all.copyOf(IV)).doFinal(all, IV, all.size - IV))
        }.getOrNull()

    fun forget() {
        file.delete()
    }
}
