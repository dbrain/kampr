package dev.kampr.shared.model

import dev.kampr.shared.util.dayFace
import dev.kampr.shared.util.localOffsetMillis
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullAccount
import dev.kampr.shared.wire.PullRequest

fun PullRequest.name(): String = plainText(repo) + if (number > 0) "#$number" else ""

fun PullRequest.reason(now: Double, offset: (Double) -> Double = ::localOffsetMillis): String {
    val who = who?.let(::plainText)?.takeIf { it.isNotEmpty() }
    val said = when (why) {
        "dismissed" -> "your review was dismissed"
        "asked" -> asked(who)
        "team" -> if (who == null) "a team of yours was asked" else "$who asked a team of yours"
        "approved" -> by("approved", who)
        "changes" -> if (who == null) "changes were asked for" else "$who asked for changes"
        "replied" -> "${who ?: "somebody"} commented after you"
        "pushed" -> "${who ?: "somebody"} pushed after you"
        "merged" -> by("merged", who)
        "closed" -> by("closed", who)
        "waiting" -> "waiting for a review"
        else -> listOfNotNull(plainText(why).takeIf { it.isNotEmpty() }, who).joinToString(" · ")
    }
    return listOfNotNull(said.takeIf { it.isNotEmpty() }, dated(`when`, now, offset)).joinToString(" · ")
}

private fun by(what: String, who: String?): String = if (who == null) what else "$what by $who"

private fun PullRequest.asked(who: String?): String {
    val whom = when {
        others <= 0 -> "you"
        others == 1 -> "you and 1 other"
        else -> "you and $others others"
    }
    return when {
        who != null -> "$who asked $whom"
        others > 0 -> "$whom were asked"
        else -> "you were asked"
    }
}

private fun dated(seconds: Long, now: Double, offset: (Double) -> Double): String? {
    if (seconds <= 0) return null
    val at = seconds * 1000.0
    return dayFace(at, now, offset(at))
}

data class PullFact(val text: String, val bad: Boolean = false)

fun PullRequest.facts(): List<PullFact> = listOfNotNull(
    when (checks) {
        "fail" -> PullFact("checks failing", bad = true)
        "pending" -> PullFact("checks running")
        else -> null
    },
    PullFact("draft").takeIf { state == "draft" },
    PullFact(state).takeIf { state in ENDED && why != state },
    reviewed()?.let(::PullFact),
)

private val ENDED = setOf("merged", "closed")

private fun PullRequest.reviewed(): String? = when {
    group != "mine" || review == why -> null
    review == null -> null
    review == "approved" -> "approved"
    review == "changes" -> "changes requested"
    review == "required" -> "needs a review".takeIf { why != "waiting" }
    else -> plainText(review)
}

fun PullRequest.botLine(now: Double, offset: (Double) -> Double = ::localOffsetMillis): String? = bot?.let {
    listOfNotNull("bot", plainText(it.who).takeIf(String::isNotEmpty), dated(it.`when`, now, offset)).joinToString(" · ")
}

fun accountLines(accounts: List<PullAccount>, machines: Map<String, String>): List<String> = accounts.flatMap { account ->
    val who = plainText(account.login) + if (account.host.isEmpty() || account.host == "github.com") "" else " at ${plainText(account.host)}"
    account.blocked.map { "${plainText(it)} needs SSO on every machine logged in as $who" } +
        listOfNotNull(account.trouble?.let { "$who on ${machines[account.node] ?: account.node} · ${plainText(it)}" })
}.distinct()
