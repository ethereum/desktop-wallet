package dev.dioxus.main

import android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_STRONG
import android.hardware.biometrics.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import android.hardware.biometrics.BiometricPrompt
import android.os.Bundle
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.view.WindowManager.LayoutParams.FLAG_SECURE
import androidx.annotation.Keep
import java.io.File
import java.io.FileOutputStream
import java.security.KeyStore
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.spec.GCMParameterSpec

typealias BuildConfig = org.ethereum.edw.signer.BuildConfig

private const val KEYSTORE = "AndroidKeyStore"
private const val KEY = "seed"
private const val CIPHER = "AES/GCM/NoPadding"
private const val IV_BYTES = 12
private const val TAG_BITS = 128

class MainActivity : WryActivity() {
    // The key never leaves this phone, so a backup of the file would be useless.
    private val file by lazy { File(noBackupFilesDir, "seed") }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(FLAG_SECURE)
    }

    @Keep
    fun hasSeed(): Boolean = file.exists()

    // Synchronized, because a second call would replace the key the first one is sealing with.
    @Keep
    @Synchronized
    fun sealSeed(seed: ByteArray) {
        try {
            check(!file.exists()) { "this phone already has a seed" }
            val spec = KeyGenParameterSpec.Builder(
                KEY,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setKeySize(256)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setIsStrongBoxBacked(true)
                .setUserAuthenticationRequired(true)
                // 0 seconds: every use needs a new unlock.
                .setUserAuthenticationParameters(
                    0,
                    KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                )
                .build()
            val key = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
                .apply { init(spec) }
                .generateKey()
            val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.ENCRYPT_MODE, key) }
            val sealed = unlock("Protect your seed", cipher).run { iv + doFinal(seed) }

            val partial = File(noBackupFilesDir, "seed.partial")
            FileOutputStream(partial).use {
                it.write(sealed)
                it.fd.sync()
            }
            check(partial.renameTo(file)) { "could not save the seed" }
        } finally {
            seed.fill(0)
        }
    }

    @Keep
    @Synchronized
    fun openSeed(): ByteArray {
        val sealed = file.readBytes()
        val key = checkNotNull(KeyStore.getInstance(KEYSTORE).apply { load(null) }.getKey(KEY, null)) {
            "this phone can no longer open its seed, because turning off the screen lock deletes the key. " +
                "Only your recovery words hold that seed now. " +
                "To create a new one, clear this app's data in Android's settings."
        }
        val cipher = Cipher.getInstance(CIPHER).apply {
            init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, sealed, 0, IV_BYTES))
        }
        return unlock("Unlock your seed", cipher)
            .doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
    }

    private fun unlock(title: String, cipher: Cipher): Cipher {
        val unlocked = CompletableFuture<Cipher>()
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                unlocked.complete(result.cryptoObject.cipher)
            }

            override fun onAuthenticationError(code: Int, message: CharSequence) {
                unlocked.completeExceptionally(IllegalStateException(message.toString()))
            }
        }
        runOnUiThread {
            BiometricPrompt.Builder(this)
                .setTitle(title)
                .setAllowedAuthenticators(BIOMETRIC_STRONG or DEVICE_CREDENTIAL)
                .build()
                .authenticate(
                    BiometricPrompt.CryptoObject(cipher),
                    CancellationSignal(),
                    mainExecutor,
                    callback,
                )
        }
        try {
            return unlocked.get()
        } catch (failure: ExecutionException) {
            throw failure.cause ?: failure
        }
    }
}
