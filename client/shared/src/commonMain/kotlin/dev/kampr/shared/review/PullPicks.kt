package dev.kampr.shared.review

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.PullCheck
import dev.kampr.shared.wire.PullSaid
import dev.kampr.shared.wire.PullThread
import kotlinx.serialization.Serializable

private const val KEY_PICKS = "git.pulls"
private const val PULLS_KEPT = 40

// Something of a pull request that can go to an agent. `preset` is whether it is picked until somebody
// says otherwise.
sealed interface PullThing {
    val id: String
    val preset: Boolean

    data class Thread(val thread: PullThread) : PullThing {
        override val id: String get() = "thread ${thread.id}"
        override val preset: Boolean get() = !thread.resolved && thread.said.firstOrNull()?.bot != true
    }

    data class Said(val said: PullSaid) : PullThing {
        override val id: String get() = "review ${said.url ?: "${said.who} ${said.`when`}"}"
        override val preset: Boolean get() = false
    }

    // By its page, which is another one each time it runs.
    data class Check(val check: PullCheck) : PullThing {
        override val id: String get() = "check ${check.name} ${check.url.orEmpty()}"
        override val preset: Boolean get() = true
    }
}

// In the order the message says them.
fun BranchPull.things(): List<PullThing> = threads.map(PullThing::Thread) + said.map(PullThing::Said) + failing.map(PullThing::Check)

// `picks` holds only what somebody changed, so what arrives later still starts as it should.
@Immutable
@Serializable
data class PullPicks(val picks: Map<String, Boolean> = emptyMap(), val note: String = "") {
    fun has(thing: PullThing): Boolean = picks[thing.id] ?: thing.preset
}

// What is picked of each pull request and what goes with it, kept on this device by its address.
@Stable
class PullPicking(private val prefs: Prefs = MemoryPrefs()) {
    private var held by mutableStateOf(prefs.map(KEY_PICKS, PullPicks.serializer()))

    fun of(url: String): PullPicks = held[url] ?: PullPicks()

    fun pick(url: String, thing: PullThing, on: Boolean) = keep(url, of(url).let { it.copy(picks = it.picks + (thing.id to on)) })

    fun note(url: String, note: String) = keep(url, of(url).copy(note = note))

    // What went is let go, so the next message holds only what has come since.
    fun sent(pull: BranchPull) {
        val all = pull.things()
        val was = of(pull.url)
        val here = all.mapTo(HashSet()) { it.id }
        keep(pull.url, PullPicks(was.picks.filterKeys { it in here } + all.filter(was::has).associate { it.id to false }))
    }

    private fun keep(url: String, picks: PullPicks) {
        val rest = (held - url).entries.toList().takeLast(PULLS_KEPT - 1).associate { it.toPair() }
        held = if (picks == PullPicks()) rest else rest + (url to picks)
        prefs.keep(KEY_PICKS, PullPicks.serializer(), held)
    }
}
