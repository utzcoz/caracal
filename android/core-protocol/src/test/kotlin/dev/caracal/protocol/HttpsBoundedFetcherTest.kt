package dev.caracal.protocol

import com.sun.net.httpserver.HttpServer
import java.io.IOException
import java.net.InetSocketAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HttpsBoundedFetcherTest {
    @Test
    fun resolveRedirectHandlesRelativeUrlsAndRejectsHttpDowngrades() {
        assertEquals(
            "https://cdn.example/v2/manifest.json",
            HttpsBoundedFetcher.resolveRedirect(
                "https://cdn.example/v1/manifest.json",
                "../v2/manifest.json",
            ),
        )
        var downgraded = false
        try {
            HttpsBoundedFetcher.resolveRedirect("https://cdn.example/a", "http://cdn.example/b")
        } catch (_: IOException) {
            downgraded = true
        }
        assertTrue(downgraded)
    }

    @Test
    fun followsLoopbackRedirectChainAndEnforcesMaxBytes() {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val port = server.address.port
        server.createContext("/start") { ex ->
            ex.responseHeaders.add("Location", "/final")
            ex.sendResponseHeaders(302, -1)
            ex.close()
        }
        server.createContext("/final") { ex ->
            val body = "hello-redirect".toByteArray(Charsets.UTF_8)
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.start()
        try {
            val got =
                HttpsBoundedFetcher.readBoundedHttps(
                    "http://127.0.0.1:$port/start",
                    maxBytes = 64,
                    allowLoopbackHttp = true,
                )
            assertEquals("hello-redirect", got.toString(Charsets.UTF_8))

            var refusedWithoutFlag = false
            try {
                HttpsBoundedFetcher.readBoundedHttps("http://127.0.0.1:$port/start", maxBytes = 64)
            } catch (_: IOException) {
                refusedWithoutFlag = true
            }
            assertTrue(refusedWithoutFlag)

            var tooBig = false
            try {
                HttpsBoundedFetcher.readBoundedHttps(
                    "http://127.0.0.1:$port/final",
                    maxBytes = 4,
                    allowLoopbackHttp = true,
                )
            } catch (_: IOException) {
                tooBig = true
            }
            assertTrue(tooBig)
        } finally {
            server.stop(0)
        }
    }
}
