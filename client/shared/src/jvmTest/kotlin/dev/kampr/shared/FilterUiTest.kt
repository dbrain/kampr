package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.FilterTerm
import dev.kampr.shared.model.Filters
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.model.SearchPrefs
import dev.kampr.shared.model.TermKind
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.parseTerm
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FindSheet
import dev.kampr.shared.ui.HerdFilterIo
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalHerdFilters
import dev.kampr.shared.ui.PaletteHost
import dev.kampr.shared.ui.PaletteSearch
import dev.kampr.shared.ui.PaletteTarget
import dev.kampr.shared.ui.PaneMenu
import dev.kampr.shared.ui.PaneSubline
import dev.kampr.shared.ui.SearchRow
import dev.kampr.shared.ui.SearchSettings
import dev.kampr.shared.ui.filterOffers
import dev.kampr.shared.ui.paletteItems
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SearchHit
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val LAP = NodeInfo("01JLAP", "lap", kind = "local")
private val HUB_NODE = NodeInfo("01JHUB", "hub")
private val UI_HERD = Herd(
    nodes = listOf(LAP, HUB_NODE),
    panes = listOf(
        PaneInfo("01JLAP/w1:p1", LAP.id, workspace = "kampr", label = "lapshell", tags = listOf("deploy")),
        PaneInfo("01JHUB/w1:p1", HUB_NODE.id, workspace = "herdr", label = "hubshell"),
    ),
    known = true,
)

private val LIVE = ConnectionStatus.Live("full")

private class FakeFilters(start: Filters) : HerdFilterIo {
    override var filters by mutableStateOf(start)
    val focused = mutableListOf<NodeInfo>()
    override fun listed(herd: Herd) = herd.filtered(filters.active, emptyList())
    override fun drop(term: FilterTerm, standing: Boolean) {
        filters = filters.drop(term, standing)
    }
    override fun clearFocus() {
        filters = filters.clearFocus()
    }
    override fun focusMachine(node: NodeInfo) {
        focused += node
    }
}

private val LISTS: Map<String, @Composable () -> Unit> = mapOf(
    "portrait" to { HerdPortrait(UI_HERD, LIVE, { 0.0 }, { null }, emptyList(), {}, null) },
    "landscape" to { HerdLandscape(UI_HERD, LIVE, { 0.0 }, { null }, emptyList(), {}, null) },
    "sidebar" to { HerdSidebar(UI_HERD, LIVE, { 0.0 }, { null }, emptyList(), null, "desk", "full", {}, {}) },
)

private fun term(text: String) = parseTerm(text)!!

@OptIn(ExperimentalTestApi::class)
class FilterUiTest {
    @Composable
    private fun Shown(io: HerdFilterIo, list: @Composable () -> Unit) {
        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalHerdFilters provides io) {
            Box(Modifier.size(1000.dp, 900.dp)) { list() }
        }
    }

    @Test
    fun everyListDrawsAChipPerTermAndNarrowsToThem() {
        for ((name, list) in LISTS) {
            runComposeUiTest {
                val io = FakeFilters(Filters(standing = listOf(term("-#ci")), focus = listOf(term("@lap"))))
                setContent { Shown(io, list) }
                onNodeWithContentDescription("Stop always applying -#ci").assertExists()
                onNodeWithContentDescription("Remove @lap").assertExists()
                onNodeWithContentDescription("Open lapshell", substring = true).assertExists()
                assertTrue(onAllNodesWithContentDescription("Open hubshell", substring = true).fetchSemanticsNodes().isEmpty(), "$name listed a machine out of focus")

                onNodeWithContentDescription("Clear the focus").performClick()
                waitForIdle()
                assertEquals(Filters(standing = listOf(term("-#ci"))), io.filters, name)
                onNodeWithContentDescription("Open hubshell", substring = true).assertExists()

                onNodeWithContentDescription("Stop always applying -#ci").performClick()
                waitForIdle()
                assertEquals(Filters(), io.filters, name)
                assertTrue(onAllNodesWithContentDescription("Clear the focus").fetchSemanticsNodes().isEmpty(), "$name kept a chip line with nothing in force")
            }
        }
    }

    @Test
    fun aMachineHeaderFocusesOnThatMachine() = runComposeUiTest {
        val io = FakeFilters(Filters())
        setContent { Shown(io, LISTS.getValue("portrait")) }
        onNodeWithContentDescription("More for hub").performClick()
        onNodeWithContentDescription("Show only hub").performClick()
        assertEquals(listOf("hub"), io.focused.map { it.name })
    }

    @Test
    fun aFilterThatLeavesNothingSaysSo() = runComposeUiTest {
        setContent { Shown(FakeFilters(Filters(focus = listOf(term("@nowhere")))), LISTS.getValue("portrait")) }
        onNodeWithText("Nothing here matches the filter.").assertExists()
    }

    @Test
    fun theRowSaysItsTags() = runComposeUiTest {
        setContent { Shown(FakeFilters(Filters()), LISTS.getValue("sidebar")) }
        onNodeWithText("#deploy", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription("tagged deploy", substring = true).assertExists()
    }

    private class FakeSearch : PaletteSearch {
        override val reaches = true
        override var everywhere by mutableStateOf(false)
        override fun reach(on: Boolean) {
            everywhere = on
        }
        override fun closed() = typed("")
        override fun counted(kind: SearchKind): Int? = 3.takeIf { kind == SearchKind.Output }
        val typed = mutableListOf<String>()
        override fun typed(query: String) {
            typed += query
        }
        override val asked: String? = "boom"
        override val rows = listOf(SearchRow(SearchKind.Output, "01JHUB", SearchHit("01JHUB/n:A", "error: boom happened", ended = true), "hub", "build"))
        override val searching = false
        override val notes = listOf("hub stopped early: it ran out of time")
    }

    @Composable
    private fun Palette(picked: MutableList<PaletteTarget>, search: PaletteSearch? = null, filter: Filters = Filters()) {
        CompositionLocalProvider(LocalTokens provides phoneTokens()) {
            PaletteHost(
                { paletteItems(UI_HERD, mosaic = false, canCreate = false, canBrowse = false, filter = filter.active) },
                { picked += it },
                Modifier.size(900.dp, 900.dp),
                offers = ::filterOffers,
                search = search,
            ) {
                Box(Modifier.size(900.dp, 900.dp)) { dev.kampr.shared.ui.PaletteBar(hint = false) }
            }
        }
    }

    @Test
    fun ctrlKListsWhatAFilterHidesAndMarksIt() = runComposeUiTest {
        setContent { Palette(mutableListOf(), filter = Filters(focus = listOf(term("@lap")))) }
        onNodeWithContentDescription("Search every pane and place").performClick()
        onNodeWithContentDescription("hubshell", substring = true).assertExists()
        onNodeWithContentDescription("hidden by a filter", substring = true).assertExists()
        assertEquals(1, onAllNodesWithContentDescription("hidden by a filter", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun aQueryThatIsATermOffersItForNowAndForGood() {
        val cases = listOf(
            "@lap" to listOf("Focus on lap" to PaletteTarget.Focus(listOf(term("@lap")))),
            "@lap @hub" to listOf("Focus on lap or hub" to PaletteTarget.Focus(listOf(term("@lap"), term("@hub")))),
            "@lap #deploy" to listOf("Focus on lap and #deploy" to PaletteTarget.Focus(listOf(term("@lap"), term("#deploy")))),
            "-@lap -@hub" to listOf(
                "Hide lap or hub for now" to PaletteTarget.Focus(listOf(term("-@lap"), term("-@hub"))),
                "Always hide lap or hub" to PaletteTarget.Stand(listOf(term("-@lap"), term("-@hub"))),
            ),
            "-is:agent" to listOf(
                "Hide agent runs for now" to PaletteTarget.Focus(listOf(term("-is:agent"))),
                "Always hide agent runs" to PaletteTarget.Stand(listOf(term("-is:agent"))),
            ),
        )
        for ((query, offered) in cases) {
            for ((title, target) in offered) {
                runComposeUiTest {
                    val picked = mutableListOf<PaletteTarget>()
                    setContent { Palette(picked) }
                    onNodeWithContentDescription("Search every pane and place").performClick()
                    onNodeWithContentDescription("Search panes and places").performTextInput(query)
                    onNodeWithContentDescription(title, substring = true).performClick()
                    assertEquals(listOf(target), picked, query)
                }
            }
        }
    }

    @Test
    fun outputHitsFillInBelowAndOpenWithTheQuery() = runComposeUiTest {
        val picked = mutableListOf<PaletteTarget>()
        val search = FakeSearch()
        setContent { Palette(picked, search) }
        onNodeWithContentDescription("Search every pane and place").performClick()
        onNodeWithContentDescription("Search panes and places").performTextInput("boom")
        waitForIdle()
        assertEquals("boom", search.typed.last())
        onNodeWithText("In output", substring = true, ignoreCase = true).assertExists()
        onNodeWithText("hub stopped early: it ran out of time").assertExists()
        onNodeWithContentDescription("error: boom happened", substring = true).performClick()
        assertEquals(listOf<PaletteTarget>(PaletteTarget.Hit(search.rows.single(), "boom")), picked)
        waitForIdle()
        assertEquals("", search.typed.last(), "closing the palette left its search running")
    }

    @Test
    fun aSearchIsWidenedByAPressOrByItsKey() = runComposeUiTest {
        val search = FakeSearch()
        setContent { Palette(mutableListOf(), search) }
        onNodeWithContentDescription("Search every pane and place").performClick()
        onNodeWithContentDescription("Everywhere", substring = true).performClick()
        assertEquals(true, search.everywhere)
        onNodeWithContentDescription("Search panes and places").performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.F) } }
        waitForIdle()
        assertEquals(false, search.everywhere)
    }

    @Test
    fun theFindBarOpensOnTheQueryItWasGiven() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(600.dp, 800.dp)) { FindSheet("p", "p", Breakpoint.Portrait, null, {}, {}, initial = "boom") }
            }
        }
        onNodeWithText("boom", useUnmergedTree = true).assertExists()
    }

    @Test
    fun tagsAreEditedFromThePaneMenuAndSavedNormalised() = runComposeUiTest {
        val sent = mutableListOf<ManageOp>()
        val pane = UI_HERD.panes.first()
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(600.dp, 800.dp)) { PaneMenu(Breakpoint.Portrait, pane, null, null, { sent += it }, {}, {}, tags = true) }
            }
        }
        onNodeWithContentDescription("Tags on lapshell", substring = true).performClick()
        onNodeWithContentDescription("Tags for this pane, separated by spaces").performTextReplacement("Deploy, CI! deploy")
        onNodeWithContentDescription("Save these tags").performClick()
        assertEquals(listOf<ManageOp>(ManageOp.PaneTags(pane.id, listOf("deploy", "ci"))), sent)
    }

    @Test
    fun aNodeThatDoesNotOfferTagsIsNotAskedForThem() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(600.dp, 800.dp)) { PaneMenu(Breakpoint.Portrait, UI_HERD.panes.first(), null, null, {}, {}, {}) }
            }
        }
        assertTrue(onAllNodesWithContentDescription("Tags on", substring = true).fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun searchSettingsTurnOffAndTune() = runComposeUiTest {
        var prefs by mutableStateOf(SearchPrefs())
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Column(Modifier.size(600.dp, 800.dp)) { SearchSettings(prefs, { prefs = it }) }
            }
        }
        onNodeWithContentDescription("Ask after 600 milliseconds of no typing").performClick()
        onNodeWithContentDescription("Search from 4 characters").performClick()
        assertEquals(SearchPrefs(pauseMs = 600, minChars = 4), prefs)
        onNodeWithContentDescription("Search what sessions printed", substring = true).performClick()
        assertEquals(false, prefs.output)
        onNodeWithContentDescription("Always search everywhere", substring = true).performClick()
        assertEquals(true, prefs.everywhere)
    }
}
