package dev.kampr.shared.net

import io.ktor.client.request.HttpRequestBuilder
import io.ktor.client.request.header
import io.ktor.http.HttpHeaders

data class Endpoint(val baseUrl: String, val token: String? = null, val gate: String? = null) {
    private val trimmed: String get() = baseUrl.trimEnd('/')

    val httpBase: String get() = trimmed

    val wsUrl: String
        get() = when {
            trimmed.startsWith("https://") -> "wss://" + trimmed.removePrefix("https://") + "/ws"
            trimmed.startsWith("http://") -> "ws://" + trimmed.removePrefix("http://") + "/ws"
            else -> "ws://$trimmed/ws"
        }

    val host: String
        get() = trimmed.substringAfter("://").substringBefore('/')

    val secure: Boolean get() = trimmed.startsWith("https://")

    // Exact spelling required: any other form fails the handshake outright.
    val subprotocol: String? get() = token?.let { "$TOKEN_SUBPROTOCOL_PREFIX$it" }

    companion object {
        const val TOKEN_SUBPROTOCOL_PREFIX = "kampr.token."
    }
}

// Caddy refuses anything to a gated node that lacks this header (or the browser's cookie) and
// strips it before proxying, so the node never sees it. docs/15.
const val GATE_HEADER = "X-Kampr-Gate"

fun HttpRequestBuilder.gated(endpoint: Endpoint) {
    endpoint.gate?.let { header(GATE_HEADER, it) }
}

fun HttpRequestBuilder.authorized(endpoint: Endpoint) {
    gated(endpoint)
    endpoint.token?.let { header(HttpHeaders.Authorization, "Bearer $it") }
}

private const val GATE_PATH = "_gate"

// A header value goes out verbatim, so the secret is held to the alphabet `kampr gate` mints from.
private val GATE_SECRET = Regex("""^[A-Za-z0-9_-]{16,128}$""")

// `https://<host>/_gate/<secret>` is the unlock link `kampr gate` prints. The origin is the node's
// address and the secret is kept apart from it. Null is a gate path that holds no valid secret.
private fun unlocked(body: String): Pair<String, String?>? {
    val host = body.substringBefore('/')
    val path = body.substringAfter('/', "")
    if (path != GATE_PATH && !path.startsWith("$GATE_PATH/")) return body to null
    val secret = path.removePrefix(GATE_PATH).removePrefix("/")
    return if (GATE_SECRET.matches(secret)) host to secret else null
}

private val IPV4 = Regex("""^\d{1,3}(\.\d{1,3}){3}$""")

// A name that can hold a public certificate takes https; anything that cannot — an address
// literal, a single-label LAN name, an mDNS name — takes http. The panel prints the result back,
// so a wrong guess is one the operator can see and correct rather than one that just fails.
private fun schemeFor(hostPort: String): String {
    val host = if (hostPort.startsWith("[")) {
        hostPort.substringBefore(']').removePrefix("[")
    } else {
        hostPort.substringBefore(':')
    }
    val lan = ':' in host ||
        IPV4.matches(host) ||
        '.' !in host ||
        host.endsWith(".local", ignoreCase = true)
    return if (lan) "http://" else "https://"
}

// What somebody reads off `kampr init` is a host and a port. Requiring the scheme as well is a
// step that only ever goes wrong, so a bare `host:port` is completed here.
fun endpointFrom(typed: String, code: String? = null): Endpoint? {
    val text = typed.trim()
    if (text.isEmpty()) return null
    val scheme = text.substringBefore("://", "")
    val rest = if (scheme.isEmpty()) text else text.substringAfter("://")
    val (body, gate) = unlocked(rest.trimEnd('/')) ?: return null
    if (body.isEmpty()) return null
    val prefix = if (scheme.isEmpty()) schemeFor(body) else "$scheme://"
    return Endpoint(prefix + body, code?.trim()?.takeIf { it.isNotEmpty() }, gate)
}

// A host a scanner is allowed to hand back: a name, an address literal, or a bracketed IPv6, with
// an optional port. Deliberately narrow — a camera decodes whatever is in front of it, and a Wi-Fi
// card, a payment code and a noticeboard poster are all QR symbols too.
private val SCANNED_HOST = Regex("""^(\[[0-9A-Fa-f:]{2,45}]|[A-Za-z0-9](?:[A-Za-z0-9._-]{0,252}[A-Za-z0-9])?)(:\d{1,5})?$""")

// A pairing code is what the node prints: six characters of its own alphabet, or the four-and-four
// form the CLI uses. Anything longer is not a code and is not going in a URL this app then dials.
private val SCANNED_CODE = Regex("""^[A-Za-z0-9-]{4,32}$""")

// `kampr-auth`'s CODE_ALPHABET and CODE_LEN. The node normalises the same way before it looks a
// code up — upper-case, then keep only these glyphs — so the dash the CLI prints between the two
// groups, and anything a phone keyboard puts in the way, fall out here exactly as they do there.
private const val CODE_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTVWXYZ"
private const val CODE_LEN = 8

// A pairing code has one length, and the node is what fixed it. That is what lets a field holding
// a whole one act on it instead of waiting for a key nobody can see on a phone.
fun pairingCodeComplete(typed: String): Boolean = typed.uppercase().count { it in CODE_ALPHABET } == CODE_LEN

// What a scanned QR turns into. The desktop's symbol is `origin#pair=<code>` and the code rides in
// the fragment on purpose — a fragment is never sent, so it reaches neither the node's access log
// nor the proxy's. Null means "that was not a Kampr node", which is the common case for a camera.
fun pairingFrom(scanned: String): Endpoint? {
    val text = scanned.trim()
    if (text.isEmpty() || text.any { it.isWhitespace() || it.code < 0x20 }) return null
    val (address, fragment) = text.substringBefore('#') to text.substringAfter('#', "")
    val scheme = address.substringBefore("://", "")
    if (scheme.isNotEmpty() && scheme != "http" && scheme != "https") return null
    val rest = (if (scheme.isEmpty()) address else address.substringAfter("://")).trimEnd('/')
    val (host, _) = unlocked(rest) ?: return null
    if (!SCANNED_HOST.matches(host)) return null
    val code = fragment
        .split('&')
        .mapNotNull { it.split('=', limit = 2).takeIf { parts -> parts.size == 2 } }
        .firstOrNull { it[0] == "pair" }
        ?.get(1)
    if (fragment.isNotEmpty() && code == null) return null
    if (code != null && !SCANNED_CODE.matches(code)) return null
    return endpointFrom(if (scheme.isEmpty()) rest else "$scheme://$rest", code)
}
