package io.github.twonet.ecnanib

import org.junit.Assert.assertEquals
import org.junit.Test

class ServerAddressTest {
    private fun read(typed: String): String = when (val read = ServerAddress.read(typed)) {
        is ServerAddress.Read.Is -> read.address.toString()
        else -> read.toString()
    }

    /** APP-002: a host alone is an address, and is reached over HTTPS. */
    @Test
    fun aHostIsReachedOverHttps() {
        assertEquals("https://ecnanib.example", read("ecnanib.example"))
        assertEquals("https://ecnanib.example", read("  https://ecnanib.example  "))
        assertEquals("https://ecnanib.example", read("HTTPS://Ecnanib.Example"))
        assertEquals("https://ecnanib.example:8443", read("ecnanib.example:8443"))
        assertEquals("https://203.0.113.7", read("203.0.113.7"))
    }

    /** Somebody may paste the address of a page: a service is at the root of its host. */
    @Test
    fun whatFollowsTheHostIsLeftOut() {
        assertEquals("https://ecnanib.example", read("https://ecnanib.example/"))
        assertEquals("https://ecnanib.example", read("https://ecnanib.example/agents/7?done=created#top"))
    }

    /** APP-003: plain HTTP is for the device itself alone. */
    @Test
    fun plainHttpIsForTheDeviceItselfAlone() {
        assertEquals("http://localhost:8080", read("http://localhost:8080"))
        assertEquals("http://127.0.0.1:8080", read("http://127.0.0.1:8080/sign-in"))
        assertEquals("NotOverHttps", read("http://ecnanib.example"))
        assertEquals("NotOverHttps", read("http://192.168.1.10:8080"))
        // What only looks like the device is another host.
        assertEquals("NotOverHttps", read("http://localhost.example"))
        assertEquals("NotOverHttps", read("http://127.0.0.1.example"))
    }

    @Test
    fun whatNamesNoHostIsNoAddress() {
        assertEquals("Empty", read(""))
        assertEquals("Empty", read("   "))
        assertEquals("NotAnAddress", read("https://"))
        assertEquals("NotAnAddress", read("not an address"))
        assertEquals("NotAnAddress", read("ftp://ecnanib.example"))
        assertEquals("NotAnAddress", read("ecnanib.example:99999"))
        assertEquals("NotAnAddress", read("ecnanib.example:0"))
    }

    /** An address that names a user is made to look like another host, and is refused. */
    @Test
    fun anAddressThatNamesAUserIsRefused() {
        assertEquals("NotAnAddress", read("https://ecnanib.example@evil.example"))
        assertEquals("NotAnAddress", read("http://localhost@evil.example"))
        assertEquals("NotAnAddress", read("https://user:secret@ecnanib.example"))
    }

    /** What is kept is read again as it was. */
    @Test
    fun anAddressIsReadAgainAsItIsKept() {
        for (typed in listOf("ecnanib.example", "http://localhost:8080", "https://ecnanib.example:8443/x")) {
            val kept = read(typed)
            assertEquals(kept, read(kept))
        }
    }

    @Test
    fun anAddressTellsWhereAPathIs() {
        val read = ServerAddress.read("ecnanib.example/agents") as ServerAddress.Read.Is
        assertEquals("https://ecnanib.example/app/v1/agents", read.address.at("/app/v1/agents"))
        assertEquals("ecnanib.example", read.address.host)
    }
}
