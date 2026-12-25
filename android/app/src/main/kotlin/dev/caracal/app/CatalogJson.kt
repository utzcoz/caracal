package dev.caracal.app

import org.json.JSONException

/**
 * Minimal RFC 8259 JSON parser used by [CatalogManager] so catalog parsing works identically on Android
 * runtime and JVM unit tests (where `org.json` is stubbed with `isReturnDefaultValues = true`).
 */
internal object CatalogJson {
    private const val UNICODE_HEX_LEN = 4
    private const val HEX_RADIX = 16
    private const val NUMBER_CHARS = "-+.0123456789eE"

    fun parseObject(input: String): Map<String, Any?> {
        val parser = Parser(input)
        val value = parser.parseValue()
        parser.skipWhitespace()
        if (parser.pos < input.length)
            throw JSONException("Trailing characters after JSON root at ${parser.pos}")
        @Suppress("UNCHECKED_CAST")
        return value as? Map<String, Any?> ?: throw JSONException("Expected JSON object at root")
    }

    private class Parser(
        private val src: String,
    ) {
        var pos: Int = 0

        fun skipWhitespace() {
            while (pos < src.length && src[pos].isWhitespace()) pos++
        }

        fun parseValue(): Any? {
            skipWhitespace()
            if (pos >= src.length) throw JSONException("Unexpected end of JSON input")
            return when (val ch = src[pos]) {
                '{' -> parseObject()
                '[' -> parseArray()
                '"' -> parseString()
                't' -> parseLiteral("true", true)
                'f' -> parseLiteral("false", false)
                'n' -> parseLiteral("null", null)
                '-',
                in '0'..'9' -> parseNumber()
                else -> throw JSONException("Unexpected char '$ch' at $pos")
            }
        }

        private fun parseObject(): Map<String, Any?> {
            expect('{')
            val map = LinkedHashMap<String, Any?>()
            skipWhitespace()
            if (consumeIf('}')) return map
            while (true) {
                skipWhitespace()
                val key = parseString()
                skipWhitespace()
                expect(':')
                map[key] = parseValue()
                skipWhitespace()
                if (consumeIf('}')) return map
                expect(',')
            }
        }

        private fun parseArray(): List<Any?> {
            expect('[')
            val list = ArrayList<Any?>()
            skipWhitespace()
            if (consumeIf(']')) return list
            while (true) {
                list.add(parseValue())
                skipWhitespace()
                if (consumeIf(']')) return list
                expect(',')
            }
        }

        private fun parseString(): String {
            expect('"')
            val sb = StringBuilder()
            while (pos < src.length) {
                val ch = src[pos++]
                when (ch) {
                    '"' -> return sb.toString()
                    '\\' -> sb.append(parseEscape())
                    else -> sb.append(ch)
                }
            }
            throw JSONException("Unterminated JSON string")
        }

        private fun parseEscape(): Char {
            if (pos >= src.length) throw JSONException("Unterminated escape sequence")
            return when (val esc = src[pos++]) {
                '"',
                '\\',
                '/' -> esc
                'b' -> '\b'
                'f' -> '\u000C'
                'n' -> '\n'
                'r' -> '\r'
                't' -> '\t'
                'u' -> parseUnicodeEscape()
                else -> throw JSONException("Invalid escape '\\$esc' at ${pos - 1}")
            }
        }

        private fun parseUnicodeEscape(): Char {
            if (pos + UNICODE_HEX_LEN > src.length) throw JSONException("Short unicode escape at $pos")
            val hex = src.substring(pos, pos + UNICODE_HEX_LEN)
            pos += UNICODE_HEX_LEN
            return hex.toInt(HEX_RADIX).toChar()
        }

        private fun parseNumber(): Number {
            val start = pos
            while (pos < src.length && src[pos] in NUMBER_CHARS) pos++
            val token = src.substring(start, pos)
            val parsed: Number? =
                if (token.contains('.') || token.contains('e', ignoreCase = true)) {
                    token.toDoubleOrNull()
                } else {
                    token.toLongOrNull()
                }
            return parsed ?: throw JSONException("Invalid number '$token' at $start")
        }

        private fun parseLiteral(literal: String, value: Any?): Any? {
            if (!src.startsWith(literal, pos)) throw JSONException("Expected '$literal' at $pos")
            pos += literal.length
            return value
        }

        private fun expect(expected: Char) {
            if (pos >= src.length || src[pos] != expected) {
                throw JSONException("Expected '$expected' at $pos")
            }
            pos++
        }

        private fun consumeIf(expected: Char): Boolean {
            val matched = pos < src.length && src[pos] == expected
            if (matched) pos++
            return matched
        }
    }
}
