package dev.caracal.protocol

import java.math.BigInteger
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.NoSuchAlgorithmException
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Arrays
import java.util.Base64

/**
 * Shared Ed25519 signature verifier using JCA `Ed25519` when available, with a pure-Kotlin RFC 8032 SPKI
 * fallback for Android 14 (API 34) devices where Conscrypt does not expose JCA `Ed25519`.
 */
object Ed25519SignatureVerifier {
    private const val SIGNATURE_ALGO = "Ed25519"
    private const val PUBKEY_LEN = 32
    private const val SIG_LEN = 64
    private const val SPKI_LEN = 44
    private const val SPKI_HEADER_LEN = 12
    private const val LAST_BYTE_IDX = 31
    private const val SIGN_BIT_SHIFT = 7
    private const val BYTE_MASK_UNSIGNED = 0xFF
    private const val BYTE_CLEAR_SIGN_MASK = 0x7F
    private const val P_SHIFT = 255
    private const val P_SUB = 19L
    private const val L_SHIFT = 252
    private const val D_NUM = -121665L
    private const val D_DEN = 121666L
    private const val BASE_Y_NUM = 4L
    private const val BASE_Y_DEN = 5L
    private const val SQRT_EXP_ADD = 3L
    private const val SQRT_EXP_DIV = 8L
    private const val HALF_DIV = 2L

    private val P: BigInteger = BigInteger.ONE.shiftLeft(P_SHIFT).subtract(BigInteger.valueOf(P_SUB))
    private val L: BigInteger =
        BigInteger.ONE.shiftLeft(L_SHIFT).add(BigInteger("27742317777372353535851937790883648493"))
    private val D: BigInteger =
        BigInteger.valueOf(D_NUM).multiply(BigInteger.valueOf(D_DEN).modInverse(P)).mod(P)
    private val TWO_D: BigInteger = D.shiftLeft(1).mod(P)
    private val SQRT_M1: BigInteger =
        BigInteger.valueOf(HALF_DIV).modPow(P.subtract(BigInteger.ONE).shiftRight(2), P)
    private val SQRT_EXP: BigInteger =
        P.add(BigInteger.valueOf(SQRT_EXP_ADD)).divide(BigInteger.valueOf(SQRT_EXP_DIV))
    private val BASE_Y: BigInteger =
        BigInteger.valueOf(BASE_Y_NUM).multiply(BigInteger.valueOf(BASE_Y_DEN).modInverse(P)).mod(P)
    private val BASE_X: BigInteger =
        BigInteger("15112221349535400772501151409588531511454012693041857206046113283949847762202")

    private val SPKI_PREFIX: ByteArray =
        byteArrayOf(0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00)

    private class ExtPoint(val x: BigInteger, val y: BigInteger, val z: BigInteger, val t: BigInteger)

    private val NEUTRAL = ExtPoint(BigInteger.ZERO, BigInteger.ONE, BigInteger.ONE, BigInteger.ZERO)
    private val BASE_POINT = ExtPoint(BASE_X, BASE_Y, BigInteger.ONE, BASE_X.multiply(BASE_Y).mod(P))

    fun verifyBase64(data: ByteArray, sigBase64: String, pubkeyBase64: String): Boolean {
        val (sigBytes, keyBytes) =
            try {
                Base64.getMimeDecoder().decode(sigBase64.trim()) to
                    Base64.getMimeDecoder().decode(pubkeyBase64.trim())
            } catch (_: IllegalArgumentException) {
                return false
            }
        return try {
            val pubKey = KeyFactory.getInstance(SIGNATURE_ALGO).generatePublic(X509EncodedKeySpec(keyBytes))
            val verifier = Signature.getInstance(SIGNATURE_ALGO)
            verifier.initVerify(pubKey)
            verifier.update(data)
            verifier.verify(sigBytes)
        } catch (_: NoSuchAlgorithmException) {
            verifySpki(data, sigBytes, keyBytes)
        } catch (_: GeneralSecurityException) {
            false
        }
    }

    fun verifySpki(message: ByteArray, signature: ByteArray, spkiPublicKey: ByteArray): Boolean {
        val validHeader =
            spkiPublicKey.size == SPKI_LEN &&
                Arrays.equals(spkiPublicKey.copyOfRange(0, SPKI_HEADER_LEN), SPKI_PREFIX)
        return validHeader && verify(message, signature, spkiPublicKey.copyOfRange(SPKI_HEADER_LEN, SPKI_LEN))
    }

    fun verify(message: ByteArray, signature: ByteArray, rawPublicKey: ByteArray): Boolean {
        if (signature.size != SIG_LEN || rawPublicKey.size != PUBKEY_LEN) return false
        val rBytes = signature.copyOfRange(0, PUBKEY_LEN)
        val sBytes = signature.copyOfRange(PUBKEY_LEN, SIG_LEN)
        val s = fromLittleEndian(sBytes)
        val pointA = decodePoint(rawPublicKey)
        val pointR = decodePoint(rBytes)
        return if (s >= L || pointA == null || pointR == null) {
            false
        } else {
            val digest = MessageDigest.getInstance("SHA-512")
            digest.update(rBytes)
            digest.update(rawPublicKey)
            digest.update(message)
            val k = fromLittleEndian(digest.digest()).mod(L)
            val lhs = scalarMul(BASE_POINT, s)
            val rhs = add(pointR, scalarMul(pointA, k))
            pointsEqual(lhs, rhs)
        }
    }

    private fun decodePoint(encoded: ByteArray): ExtPoint? {
        if (encoded.size != PUBKEY_LEN) return null
        val yBytes = encoded.copyOf()
        val signBit = (yBytes[LAST_BYTE_IDX].toInt() ushr SIGN_BIT_SHIFT) and 1
        yBytes[LAST_BYTE_IDX] = (yBytes[LAST_BYTE_IDX].toInt() and BYTE_CLEAR_SIGN_MASK).toByte()
        val y = fromLittleEndian(yBytes)
        val x = if (y < P) recoverX(y, signBit) else null
        return x?.let { ExtPoint(it, y, BigInteger.ONE, it.multiply(y).mod(P)) }
    }

    private fun recoverX(y: BigInteger, signBit: Int): BigInteger? {
        val y2 = y.multiply(y).mod(P)
        val u = y2.subtract(BigInteger.ONE).mod(P)
        val v = D.multiply(y2).add(BigInteger.ONE).mod(P)
        if (v.signum() == 0) return null
        val x2 = u.multiply(v.modInverse(P)).mod(P)
        var x = if (u.signum() == 0) BigInteger.ZERO else x2.modPow(SQRT_EXP, P)
        if (x.multiply(x).mod(P) != x2) {
            x = x.multiply(SQRT_M1).mod(P)
        }
        val invalid = x.multiply(x).mod(P) != x2 || (x.signum() == 0 && signBit == 1)
        return when {
            invalid -> null
            x.testBit(0) != (signBit == 1) -> P.subtract(x)
            else -> x
        }
    }

    private fun add(p1: ExtPoint, p2: ExtPoint): ExtPoint {
        val a = p1.y.subtract(p1.x).multiply(p2.y.subtract(p2.x)).mod(P)
        val b = p1.y.add(p1.x).multiply(p2.y.add(p2.x)).mod(P)
        val c = p1.t.multiply(TWO_D).multiply(p2.t).mod(P)
        val d = p1.z.shiftLeft(1).multiply(p2.z).mod(P)
        val e = b.subtract(a).mod(P)
        val f = d.subtract(c).mod(P)
        val g = d.add(c).mod(P)
        val h = b.add(a).mod(P)
        return ExtPoint(
            e.multiply(f).mod(P),
            g.multiply(h).mod(P),
            f.multiply(g).mod(P),
            e.multiply(h).mod(P),
        )
    }

    private fun scalarMul(point: ExtPoint, scalar: BigInteger): ExtPoint {
        var result = NEUTRAL
        var addend = point
        var k = scalar
        while (k.signum() > 0) {
            if (k.testBit(0)) {
                result = add(result, addend)
            }
            addend = add(addend, addend)
            k = k.shiftRight(1)
        }
        return result
    }

    private fun pointsEqual(p1: ExtPoint, p2: ExtPoint): Boolean {
        val eqX = p1.x.multiply(p2.z).subtract(p2.x.multiply(p1.z)).mod(P).signum() == 0
        val eqY = p1.y.multiply(p2.z).subtract(p2.y.multiply(p1.z)).mod(P).signum() == 0
        return eqX && eqY
    }

    private fun fromLittleEndian(bytes: ByteArray): BigInteger {
        val be = ByteArray(bytes.size)
        for (i in bytes.indices) {
            be[bytes.size - 1 - i] = (bytes[i].toInt() and BYTE_MASK_UNSIGNED).toByte()
        }
        return BigInteger(1, be)
    }
}
