package dev.caracal.app

internal object DebianVersionComparator {
    private const val CHAR_TILDE = -1
    private const val CHAR_NON_LETTER_OFFSET = 256

    fun compare(a: String, b: String): Int {
        val (epochA, restA) = splitEpoch(a.trim())
        val (epochB, restB) = splitEpoch(b.trim())
        val epochCmp = epochA.compareTo(epochB)
        return if (epochCmp != 0) {
            epochCmp
        } else {
            val (upA, revA) = splitRevision(restA)
            val (upB, revB) = splitRevision(restB)
            val upCmp = compareVersionPart(upA, upB)
            if (upCmp != 0) upCmp else compareVersionPart(revA, revB)
        }
    }

    private fun splitEpoch(version: String): Pair<Long, String> {
        val colonIdx = version.indexOf(':')
        return if (colonIdx > 0) {
            val epoch = version.substring(0, colonIdx).toLongOrNull() ?: 0L
            epoch to version.substring(colonIdx + 1)
        } else {
            0L to version
        }
    }

    private fun splitRevision(version: String): Pair<String, String> {
        val dashIdx = version.lastIndexOf('-')
        return if (dashIdx >= 0) {
            version.substring(0, dashIdx) to version.substring(dashIdx + 1)
        } else {
            version to "0"
        }
    }

    private fun compareVersionPart(a: String, b: String): Int {
        var i = 0
        var j = 0
        var result = 0
        while (result == 0 && (i < a.length || j < b.length)) {
            val nonDigitCmp = compareNonDigitRun(a, i, b, j)
            result = nonDigitCmp.first
            i = nonDigitCmp.second
            j = nonDigitCmp.third
            if (result == 0) {
                val digitCmp = compareDigitRun(a, i, b, j)
                result = digitCmp.first
                i = digitCmp.second
                j = digitCmp.third
            }
        }
        return result
    }

    private fun hasNonDigitAt(text: String, idx: Int): Boolean = idx < text.length && !text[idx].isDigit()

    private fun compareNonDigitRun(a: String, startI: Int, b: String, startJ: Int): Triple<Int, Int, Int> {
        var i = startI
        var j = startJ
        while (hasNonDigitAt(a, i) || hasNonDigitAt(b, j)) {
            val wa = if (hasNonDigitAt(a, i)) charOrder(a[i]) else 0
            val wb = if (hasNonDigitAt(b, j)) charOrder(b[j]) else 0
            if (wa != wb) return Triple(wa.compareTo(wb), i, j)
            if (hasNonDigitAt(a, i)) i++
            if (hasNonDigitAt(b, j)) j++
        }
        return Triple(0, i, j)
    }

    private fun compareDigitRun(a: String, startI: Int, b: String, startJ: Int): Triple<Int, Int, Int> {
        var i = startI
        var j = startJ
        while (i < a.length && a[i] == '0') i++
        while (j < b.length && b[j] == '0') j++
        val startDigitsA = i
        val startDigitsB = j
        while (i < a.length && a[i].isDigit()) i++
        while (j < b.length && b[j].isDigit()) j++
        val lenA = i - startDigitsA
        val lenB = j - startDigitsB
        val cmp =
            if (lenA != lenB) {
                lenA.compareTo(lenB)
            } else {
                a.substring(startDigitsA, i).compareTo(b.substring(startDigitsB, j))
            }
        return Triple(cmp, i, j)
    }

    private fun charOrder(ch: Char): Int =
        when {
            ch == '~' -> CHAR_TILDE
            ch.isLetter() -> ch.code
            else -> ch.code + CHAR_NON_LETTER_OFFSET
        }
}
