package dev.kampr.shared

import dev.kampr.shared.model.Filter
import dev.kampr.shared.model.FilterTerm
import dev.kampr.shared.model.Filters
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.TermKind
import dev.kampr.shared.model.asPane
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.parseTerm
import dev.kampr.shared.model.parseTerms
import dev.kampr.shared.model.tagsOf
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.HistoryEntry
import dev.kampr.shared.wire.HistoryExit
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private val DEV = NodeInfo("01JDEV", "dev", kind = "local")
private val BOX = NodeInfo("01JBOX", "box", containers = listOf(ContainerInfo("c1", "redis", state = "running")))

private val FILTER_HERD = Herd(
    nodes = listOf(DEV, BOX),
    panes = listOf(
        PaneInfo("01JDEV/w1:p1", DEV.id, agentStatus = "idle", tags = listOf("deploy")),
        PaneInfo("01JDEV/w2:p1", DEV.id, agent = "claude", agentStatus = "blocked"),
        PaneInfo("01JDEV/fleet:RUN", DEV.id, agentStatus = "working", fleet = FleetInfo("RUN", "Claude on dev", "make")),
        PaneInfo("01JDEV/fleet:BOARD", DEV.id, fleet = FleetInfo("BOARD", null, "uptime")),
        PaneInfo("01JBOX/n:SH", BOX.id, provider = "native", agentStatus = "working"),
    ),
)

private val ENDED = listOf(
    HistoryEntry("01JBOX/fleet:OLD", BOX.id, "OLD", "fleet", command = "make", grant = "Claude on box", endedUnix = 1_765_260_100, exit = HistoryExit(code = 0)),
    HistoryEntry("01JDEV/n:GONE", DEV.id, "GONE", "native", command = "bash", tags = listOf("deploy"), endedUnix = 1_765_260_000, exit = HistoryExit(code = 127)),
).map { it.asPane() }

private fun terms(vararg text: String) = Filter(text.map { parseTerm(it) ?: error("not a term: $it") })

// What the list would draw: every pane under every machine, and each container by name.
private fun shown(filter: Filter): Set<String> {
    val herd = FILTER_HERD.filtered(filter, ENDED)
    return (herd.groups().flatMap { g -> g.panes.map { it.id } } + herd.nodes.flatMap { n -> n.containers.map { "docker:${it.name}" } }).toSet()
}

private const val SHELL = "01JDEV/w1:p1"
private const val CLAUDE = "01JDEV/w2:p1"
private const val RUN = "01JDEV/fleet:RUN"
private const val BOX_SHELL = "01JBOX/n:SH"
private const val REDIS = "docker:redis"
private const val OLD = "01JBOX/fleet:OLD"
private const val GONE = "01JDEV/n:GONE"

class FilterTest {
    @Test
    fun eachTermParsesAndPrintsAsTyped() {
        val cases = listOf(
            "@dev" to FilterTerm(TermKind.Machine, "dev"),
            "-@dev" to FilterTerm(TermKind.Machine, "dev", exclude = true),
            "is:agent" to FilterTerm(TermKind.Is, "agent"),
            "-is:agent" to FilterTerm(TermKind.Is, "agent", exclude = true),
            "is:ended" to FilterTerm(TermKind.Is, "ended"),
            "#deploy" to FilterTerm(TermKind.Tag, "deploy"),
            "agent:Claude on dev" to FilterTerm(TermKind.Agent, "Claude on dev"),
            "-agent:Claude on dev" to FilterTerm(TermKind.Agent, "Claude on dev", exclude = true),
        )
        for ((text, term) in cases) {
            assertEquals(term, parseTerm(text), text)
            assertEquals(text, term.text, text)
        }
    }

    @Test
    fun termsTypedTogetherParseTogetherOrNotAtAll() {
        val cases = listOf(
            "@dev @box" to listOf("@dev", "@box"),
            " @dev  #deploy -is:agent " to listOf("@dev", "#deploy", "-is:agent"),
            "@dev agent:Claude on dev" to listOf("@dev", "agent:Claude on dev"),
            "@dev @dev" to listOf("@dev"),
            "@dev box" to null,
            "cargo test" to null,
            "" to null,
        )
        for ((text, expected) in cases) assertEquals(expected?.map { parseTerm(it)!! }, parseTerms(text), text)
    }

    @Test
    fun aFocusOnSeveralMachinesShowsEachOfThem() {
        val filters = Filters().focusOn(listOf(parseTerm("@dev")!!, parseTerm("@box")!!))
        assertEquals(setOf(SHELL, CLAUDE, RUN, BOX_SHELL, REDIS), shown(filters.active))
        assertEquals(listOf(parseTerm("@box")!!), filters.focusOn(listOf(parseTerm("@box")!!)).focus, "a new machine focus replaces the old ones")
    }

    @Test
    fun whatIsNotATermIsSearchedFor() {
        val cases = listOf("", "dev", "@", "is:", "is:bogus", "#", "#!!", "agent:", "@dev box", "cargo test", "-")
        for (text in cases) assertEquals(null, parseTerm(text), text)
    }

    @Test
    fun aTagTermIsNormalisedAsATagIs() {
        assertEquals(FilterTerm(TermKind.Tag, "deploy"), parseTerm("#Deploy"))
        assertEquals(FilterTerm(TermKind.Is, "agent"), parseTerm("IS:Agent"))
    }

    @Test
    fun includesOfOneKindAreAlternativesAndKindsMustAllHold() {
        val all = setOf(SHELL, CLAUDE, RUN, BOX_SHELL, REDIS)
        val cases = listOf(
            terms() to all,
            terms("@dev") to setOf(SHELL, CLAUDE, RUN),
            terms("@D") to setOf(SHELL, CLAUDE, RUN),
            terms("@dev", "@box") to all,
            terms("-@dev") to setOf(BOX_SHELL, REDIS),
            terms("is:terminal") to setOf(SHELL, CLAUDE, BOX_SHELL),
            terms("is:docker") to setOf(REDIS),
            terms("is:agent") to setOf(RUN),
            terms("-is:agent") to setOf(SHELL, CLAUDE, BOX_SHELL, REDIS),
            terms("is:waiting") to setOf(CLAUDE),
            terms("is:working") to setOf(RUN, BOX_SHELL),
            terms("is:terminal", "is:docker") to setOf(SHELL, CLAUDE, BOX_SHELL, REDIS),
            terms("is:working", "@box") to setOf(BOX_SHELL),
            terms("#deploy") to setOf(SHELL),
            terms("-#deploy") to setOf(CLAUDE, RUN, BOX_SHELL, REDIS),
            terms("agent:claude on dev") to setOf(RUN),
            terms("is:ended") to setOf(OLD, GONE),
            terms("is:ended", "@dev") to setOf(GONE),
            terms("is:ended", "-is:agent") to setOf(GONE),
            terms("is:ended", "#deploy") to setOf(GONE),
            terms("is:ended", "is:terminal", "#deploy") to setOf(SHELL, GONE),
        )
        for ((filter, expected) in cases) assertEquals(expected, shown(filter), filter.terms.joinToString(" ") { it.text })
    }

    @Test
    fun aMachineWithNothingLeftIsDroppedOnlyWhenTheFilterNarrowsWhatIsInIt() {
        fun machines(vararg text: String) = FILTER_HERD.filtered(terms(*text), ENDED).nodes.map { it.name }
        assertEquals(listOf("dev"), machines("@dev"))
        assertEquals(listOf("box"), machines("is:docker"))
        assertEquals(listOf("dev", "box"), machines("-is:agent"))
        assertEquals(listOf("dev"), machines("is:waiting"))
    }

    @Test
    fun theArchiveIsListedAfterTheLiveOnesInTheOrderGiven() {
        val panes = FILTER_HERD.filtered(terms("is:ended", "is:terminal"), ENDED).groups().single { it.node.id == DEV.id }.panes.map { it.id }
        assertEquals(listOf(CLAUDE, SHELL, GONE), panes)
    }

    @Test
    fun anArchivedRunIsAnAgentsAndAnArchivedSessionATerminal() {
        val herd = FILTER_HERD.filtered(terms("is:ended"), ENDED)
        val groups = herd.groups().associateBy { it.node.id }
        assertEquals(listOf(GONE), groups.getValue(DEV.id).terminals.map { it.id })
        assertEquals(listOf(OLD), groups.getValue(BOX.id).background.map { it.id })
        assertEquals("exited 127", dev.kampr.shared.model.nativeFacts(groups.getValue(DEV.id).terminals.single()).single())
    }

    @Test
    fun aFocusHoldsBesideTheStandingOnesAndClearsWithoutThem() {
        val hide = parseTerm("-is:agent")!!
        val dev = parseTerm("@dev")!!
        val box = parseTerm("@box")!!
        val filters = Filters().stand(listOf(hide)).focusOn(listOf(dev))
        assertEquals(listOf(hide, dev), filters.active.terms)
        assertEquals(listOf(box), filters.focusOn(listOf(box)).focus, "a second machine focus replaces the first")
        assertEquals(listOf(dev, parseTerm("is:ended")!!), filters.focusOn(listOf(parseTerm("is:ended")!!)).focus)
        assertEquals(Filters(standing = listOf(hide)), filters.clearFocus())
        assertEquals(Filters(focus = listOf(dev)), filters.drop(hide, standing = true))
        assertEquals(Filters(standing = listOf(hide, dev)), filters.stand(listOf(dev)), "standing a focused term moves it")
    }

    @Test
    fun bothLifetimesSurviveTheirEncoding() {
        val filters = Filters(listOf(parseTerm("-is:agent")!!, parseTerm("-agent:Claude on dev")!!), listOf(parseTerm("@dev")!!))
        assertEquals(filters, Filters.decode(Filters.encode(filters.standing), Filters.encode(filters.focus)))
        assertEquals(Filters(), Filters.decode(null, "garbage\nis:bogus"))
    }

    @Test
    fun tagsAreNormalisedAsTheNodeKeepsThem() {
        val cases = listOf(
            "deploy" to listOf("deploy"),
            "#Deploy CI" to listOf("deploy", "ci"),
            "a, b,,a" to listOf("a", "b"),
            "v1.2_rc-3" to listOf("v1.2_rc-3"),
            "héllo wörld!" to listOf("hllo", "wrld"),
            "!!! ###" to emptyList(),
            "x".repeat(40) to listOf("x".repeat(32)),
            (1..20).joinToString(" ") { "t$it" } to (1..16).map { "t$it" },
        )
        for ((typed, tags) in cases) assertEquals(tags, tagsOf(typed), typed)
    }
}
