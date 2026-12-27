package io.github.twonet.ecnanib

import java.net.URI
import java.net.URISyntaxException

/**
 * Where an Ecnanib service is: its scheme, its host and its port, and nothing after them
 * (APP-002). A service is at the root of its host.
 *
 * The app reaches a service over HTTPS only (APP-003). Plain HTTP is taken for the device
 * itself alone, where an operator tries the service out through `adb reverse`: nothing of it
 * crosses a network.
 */
class ServerAddress private constructor(private val origin: String, val host: String) {

    /** The address of [path] at the service. */
    fun at(path: String): String = origin + path

    /** The address as it is kept, and as [read] takes it again. */
    override fun toString(): String = origin

    override fun equals(other: Any?): Boolean = other is ServerAddress && other.origin == origin

    override fun hashCode(): Int = origin.hashCode()

    /** What [read] makes of what somebody typed. */
    sealed interface Read {
        data class Is(val address: ServerAddress) : Read

        /** Nothing was typed. */
        data object Empty : Read

        /** What was typed names no host. */
        data object NotAnAddress : Read

        /** An address that is not reached over HTTPS, and is not the device itself. */
        data object NotOverHttps : Read
    }

    companion object {
        /** The hosts that are the device itself, as the network security configuration names them. */
        private val THIS_DEVICE = setOf("localhost", "127.0.0.1")

        /**
         * The address that [typed] names. Without a scheme it is taken for HTTPS, and whatever
         * follows the host and the port is left out: somebody may paste the address of a page.
         */
        fun read(typed: String): Read {
            val text = typed.trim()
            if (text.isEmpty()) return Read.Empty
            val uri = try {
                URI(if ("://" in text) text else "https://$text")
            } catch (_: URISyntaxException) {
                return Read.NotAnAddress
            }
            val scheme = uri.scheme?.lowercase()
            val host = uri.host?.lowercase()
            // No address of a service names a user: what does is made to look like another host.
            if (host.isNullOrEmpty() || uri.userInfo != null) return Read.NotAnAddress
            if (uri.port == 0 || uri.port > 65535) return Read.NotAnAddress
            return when {
                scheme == "https" -> Read.Is(of("https", host, uri.port))
                scheme == "http" && host in THIS_DEVICE -> Read.Is(of("http", host, uri.port))
                scheme == "http" -> Read.NotOverHttps
                else -> Read.NotAnAddress
            }
        }

        private fun of(scheme: String, host: String, port: Int): ServerAddress {
            val told = if (port == -1) "" else ":$port"
            return ServerAddress("$scheme://$host$told", host)
        }
    }
}
