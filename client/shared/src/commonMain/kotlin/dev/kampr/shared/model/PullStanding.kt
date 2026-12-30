package dev.kampr.shared.model

import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.PullThread

val BranchPull.name: String get() = "#$number"

val BranchPull.unresolved: List<PullThread> get() = threads.filterNot { it.resolved }

val BranchPull.over: Boolean get() = state == "merged" || state == "closed"

private fun counted(n: Int, one: String): String = if (n == 1) "1 $one" else "$n ${one}s"

// How it stands, what is wrong first. One that is over has nothing left to do about it.
fun BranchPull.standing(): List<PullFact> {
    if (over) return listOf(PullFact(state))
    val failed = failing.size + (more["failing"] ?: 0)
    return listOfNotNull(
        when {
            failed > 0 -> PullFact("${counted(failed, "check")} failing", bad = true)
            checks == "fail" -> PullFact("checks failing", bad = true)
            else -> null
        },
        if (pending > 0) PullFact("${counted(pending, "check")} running") else null,
        PullFact("checks passed").takeIf { checks == "pass" },
        when (review) {
            null -> null
            "approved" -> PullFact("approved")
            "changes" -> PullFact("changes requested", bad = true)
            "required" -> PullFact("needs a review")
            else -> PullFact(plainText(review))
        },
        unresolved.size.takeIf { it > 0 }?.let { PullFact(counted(it, "unresolved thread")) },
        PullFact("draft").takeIf { state == "draft" },
    )
}

// The same for a title bar: only what somebody would act on, or how it ended.
fun BranchPull.brief(): List<PullFact> {
    if (over) return standing()
    val failed = failing.size + (more["failing"] ?: 0)
    return listOfNotNull(
        PullFact(if (failed > 0) "$failed failing" else "failing", bad = true).takeIf { failed > 0 || checks == "fail" },
        PullFact(counted(unresolved.size, "thread")).takeIf { unresolved.isNotEmpty() },
    )
}
