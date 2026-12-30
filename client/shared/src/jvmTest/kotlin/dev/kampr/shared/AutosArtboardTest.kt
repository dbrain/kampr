package dev.kampr.shared

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.draftOf
import dev.kampr.shared.model.newDraft
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.AutoThingActions
import dev.kampr.shared.ui.AutoThingScreen
import dev.kampr.shared.ui.AutosActions
import dev.kampr.shared.ui.AutosScreen
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPageWide
import dev.kampr.shared.ui.PickPane
import dev.kampr.shared.ui.RuleEditor
import dev.kampr.shared.ui.RuleEditorActions
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.AutoWould
import dev.kampr.shared.wire.Autos
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ServerMsg
import kotlinx.serialization.json.JsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOW = AUTO_NOW * 1000.0
private val NODES = listOf(NodeInfo("H", "comingclean"), NodeInfo("S", "claude-sandbox"))
private val ABOUT = AutoAbout("pr", "megaport/klaxon#228 decode OSPF state change traps", mapOf("repo" to JsonPrimitive("megaport/klaxon"), "url" to JsonPrimitive(KLAXON)), listOf("prs", "R1", "R2"))
private val BEGINNER = AUTOS.copy(rules = AUTOS.rules.take(2), waiting = emptyList(), log = emptyList(), starters = AUTO_STARTERS)
private val PICKS: PickPane = { onPick, _ -> LaunchedEffect(Unit) { onPick("S/n:4") } }

@OptIn(ExperimentalTestApi::class)
class AutosArtboardTest {
    private val sent = mutableListOf<ClientMsg.Manage>()

    private fun AutosBook.answered(say: ServerMsg.Managed.() -> ServerMsg.Managed) = sent.last().let { acked(ServerMsg.Managed(it.request.op, true, null, rid = it.rid).say()) }

    private fun told(autos: Autos = AUTOS, writes: Boolean = true): AutosBook = AutosBook({ "H" }, { writes }) { sent += it as ClientMsg.Manage }.apply {
        ask()
        answered { copy(autos = autos) }
    }

    private fun lastWrite() = sent.last { it.request !is AutoOp.ListAll }.request

    private fun list(name: String, make: () -> AutosBook = ::told, went: MutableSet<String> = mutableSetOf(), act: SkikoComposeUiTest.() -> Unit = {}) = each { frame, ground ->
        val book = make()
        val actions = AutosActions({ went += "back" }, { went += "new" }, { went += "edit ${it.id}" }, { went += "pane $it" }, { went += "url $it" }, { went += "starter ${it.rule.name}" })
        shoot("autos-$name", frame, ground, act) {
            CompositionLocalProvider(LocalPageWide provides (frame == Frame.Desktop)) { AutosScreen(book, NAMES, NOW, actions) }
        }
    }

    private fun each(draw: (Frame, Ground) -> File) {
        for (ground in Ground.entries) for (frame in Frame.entries) assertTrue(draw(frame, ground).length() > 0)
    }

    private fun editor(name: String, start: RuleDraft, book: () -> AutosBook = ::told, done: () -> Unit = {}, act: SkikoComposeUiTest.(AutosBook) -> Unit = {}) = each { frame, ground ->
        val held = book()
        var draft by mutableStateOf(start)
        shoot("autos-$name", frame, ground, { act(held) }) {
            CompositionLocalProvider(LocalPageWide provides (frame == Frame.Desktop)) { RuleEditor(held, draft, NODES, NAMES, NOW, RuleEditorActions({ draft = it }, {}, done), PICKS) }
        }
    }

    private fun SkikoComposeUiTest.count(said: String): Int = onAllNodes(hasContentDescription(said, substring = true).or(hasText(said, substring = true))).fetchSemanticsNodes().size

    private fun SkikoComposeUiTest.type(label: String, text: String) {
        onNodeWithContentDescription(label).performTextReplacement(text)
        mainClock.advanceTimeBy(200)
    }

    @Test
    fun rulesWhatWaitsAndWhatHappened() {
        val went = mutableSetOf<String>()
        list("list", went = went) {
            assertEquals(1, count("When you're asked for a review, if repository is megaport/*, run llm-pr-review {url} on claude-sandbox"))
            assertEquals(1, count("When moon.rose, if phase near full, turn the lights on"), "a trigger, a test and an action from a newer hub")
            assertEquals(1, count("sam pushed to it"))
            assertEquals(1, count("Exploded"), "an outcome from a newer hub")
            assertEquals(1, count("Just once, until"))
            tap("New automation")
            tap("Edit Review it")
            tap("Review it, klaxon#228 decode OSPF traps, Done")
            tap("Review it, klaxon#227 spelling, Failed · claude-sandbox is offline")
            tap("Open klaxon#228 decode OSPF traps")
        }
        assertEquals(setOf("new", "edit R1", "pane S/f:3", "url https://github.com/megaport/klaxon/pull/227", "url $KLAXON"), went)
    }

    @Test
    fun eachSwitchAndAnswerIsItsOp() {
        for ((press, op) in listOf(
            "Review it. When you're" to AutoOp.SetRule("H", REVIEW.copy(enabled = false)),
            "An agent needs you. When" to AutoOp.SetRule("H", AUTOS.rules.first().copy(enabled = false)),
            "Stop all automations" to AutoOp.Pause("H", true),
            "Run: Look again" to AutoOp.Run("H", "W1"),
            "Not now: Look again" to AutoOp.Dismiss("H", "W1"),
        )) {
            list("pressed") { tap(press) }
            assertEquals<Any>(op, lastWrite(), press)
        }
    }

    @Test
    fun aDeviceThatMayOnlyLookHasNothingToPress() = list("readonly", { told(AUTOS.copy(paused = true), writes = false) }) {
        for (control in listOf("New automation", "Edit ", "Run: ", "Not now: ", "Stop all")) assertEquals(0, count(control), control)
        assertEquals(1, count("All automations are stopped."))
        assertEquals(1, count("From a newer hub · off"))
    }

    @Test
    fun aRefusalIsSaidOverTheList() = list("refused", {
        told().apply {
            run("W1")
            val asked = sent.last()
            acked(ServerMsg.Managed("auto.run", false, null, rid = asked.rid, message = "that is no longer waiting"))
        }
    }) { assertEquals(1, count("Not done · that is no longer waiting")) }

    @Test
    fun whatIsInLineSaysWhyAndIsRunOrDropped() {
        val queued = AUTOS.copy(queue = AUTO_QUEUE)
        list("queue", { told(queued) }) {
            for (said in listOf("Up next · 4", "Waiting for claude-sandbox to come back", "In 4 min")) assertEquals(1, count(said), said)
            assertEquals(1 to 1, count("Next in turn") to count("Waiting its turn"))
            tap("Run now: Look again")
            assertEquals<Any>(AutoOp.Run("H", "Q4"), lastWrite())
            tap("Drop: Review it")
        }
        assertEquals<Any>(AutoOp.Dismiss("H", "Q1"), lastWrite())
        list("queue-readonly", { told(queued, writes = false) }) {
            assertEquals(1, count("Next in turn"))
            assertEquals(0, count("Run now: ") + count("Drop: "))
        }
    }

    @Test
    fun aPressThatHasToWaitIsNotCalledDone() = list("queued", {
        told().apply {
            run("W1")
            sent.last().let { acked(ServerMsg.Managed("auto.run", true, null, rid = it.rid, queued = "offline")) }
        }
    }) {
        assertEquals(1, count("Not started yet · Look again · it starts when its machine comes back"))
        assertEquals(0, count("Done · Look again"))
    }

    @Test
    fun aFirstRuleBeginsFromOneReadyMade() {
        val went = mutableSetOf<String>()
        list("starters", { told(BEGINNER) }, went) {
            assertEquals(1, count("Make your first one"))
            assertEquals(1, count("on a machine you choose"))
            tap("Begin with: Have an agent review")
            tap("Start a new automation from nothing")
        }
        assertEquals(setOf("starter Review what I'm asked to", "new"), went)
        list("own", { told(AUTOS.copy(starters = AUTO_STARTERS, rules = AUTOS.rules.map { if (it.id == REVIEW.id) it.copy(atOnce = 2) else it })) }) {
            assertEquals(1, count("Up to 2 at once"))
            assertEquals(0, count("Begin with: "), "somebody with a rule of their own")
        }
        list("starters-readonly", { told(BEGINNER, writes = false) }) { assertEquals(0, count("Begin with: ")) }
    }

    @Test
    fun aStarterIsKeptOnceItsMachineIsChosen() {
        editor("starter", newDraft(), { told(BEGINNER) }) {
            tap("Begin with: Have an agent review")
            assertEquals(0, count("Begin with: "), "one has been begun")
            assertEquals(1, count("Before it can be saved"))
            onNodeWithContentDescription("Save this automation").assertIsNotEnabled()
            onNodeWithContentDescription("Show what this would have done lately").assertIsNotEnabled()
            tap("Run on claude-sandbox")
            onNodeWithContentDescription("Show what this would have done lately").assertIsEnabled()
            assertEquals(0, count("Before it can be saved") + count("Choose the machine to run on."))
            tap("Save this automation")
        }
        assertEquals<Any>(AutoOp.SetRule("H", AUTO_STARTERS[0].rule.let { it.copy(`do` = listOf(it.`do`.single().copy(node = "S"))) }), lastWrite())
    }

    @Test
    fun whenAndHowManyAreChosenInPlainWords() {
        editor("limits", draftOf(REVIEW.copy(wait = 90))) {
            assertEquals(1, count("Wait for 90 seconds of quiet"), "one set elsewhere")
            tap("Wait for 5 minutes of quiet")
            tap("Up to 2 at once")
            type("How many at once", "3")
            tap("Save this automation")
        }
        assertEquals<Any>(AutoOp.SetRule("H", REVIEW.copy(wait = 300, atOnce = 3)), lastWrite())
        editor("limits-all", draftOf(REVIEW.copy(wait = 300, atOnce = 3))) {
            tap("Don't wait")
            tap("All at once")
            tap("Save this automation")
        }
        assertEquals<Any>(AutoOp.SetRule("H", REVIEW.copy(atOnce = 0)), lastWrite())
        editor("limits-told", draftOf(AUTOS.rules[0].copy(id = "R7", builtin = false))) {
            assertEquals(0, count("of quiet") + count("One at a time"))
            assertEquals(1, count("shows how things are now"))
        }
    }

    @Test
    fun aRuleIsMadeFromWhatTheHubAnnounces() {
        editor("new", newDraft()) {
            assertEquals(1, count("The tide turned"), "a trigger this app has never heard of")
            onNodeWithContentDescription("Save this automation").assertIsNotEnabled()
            assertEquals(0, count("Turn the lights on"), "nothing to fill it in with")
            tap("You're asked for a review")
            tap("Add a condition")
            tap("Compare: Repository")
            tap("Is like for Repository")
            type("Value for Repository", "megaport/*")
            tap("Add a condition")
            tap("Compare: Marked in the list")
            tap("Is not for Marked in the list")
            tap("Marked in the list no")
            tap("Add: Run a command")
            tap("Run on claude-sandbox")
            type("Command to run", "llm-pr-review --note \"two words\"")
            tap("Put in {url}")
            type("Folder to run it in", "~/src")
            tap("Add: Prompt an agent")
            tap("Choose the session to prompt", substring = false)
            type("What to say", "Look at {title}")
            assertEquals(1, count("{title} can't be filled in here."))
            type("What to say", "Look at {url}")
            assertEquals(0, count("can't be filled in"))
            tap("Ask me first")
            tap("Just once")
            tap("For 3 days")
            type("At most this many times a day", "5")
            tap("Save this automation")
        }
        val want = AutoRule(
            name = "You're asked for a review",
            on = listOf("pr.asked"),
            `when` = listOf(AutoTest("repo", "like", "megaport/*"), AutoTest("marked", "not", "yes,no")),
            `do` = listOf(AutoAct("run", node = "S", args = listOf("llm-pr-review", "--note", "two words", "{url}"), cwd = "~/src"), AutoAct("prompt", pane = "S/n:4", text = "Look at {url}")),
            start = "tap",
            most = 5,
            once = true,
            until = AUTO_NOW + 3 * 86_400,
        )
        assertEquals<Any>(AutoOp.SetRule("H", want), lastWrite())
    }

    @Test
    fun aBuiltInRuleIsNarrowedButNeverDeletedOrTurnedIntoAnother() {
        editor("builtin", draftOf(AUTOS.rules[1])) {
            for (control in listOf("Delete this automation", "Add: ", "You're asked for a review for", "Ask me first")) assertEquals(0, count(control), control)
            tap("Add a condition")
            tap("Compare: Repository")
            type("Value for Repository", "megaport/klaxon")
            tap("Save this automation")
        }
        assertEquals<Any>(AutoOp.SetRule("H", AUTOS.rules[1].copy(`when` = AUTOS.rules[1].`when` + AutoTest("repo", "is", "megaport/klaxon"))), lastWrite())
    }

    @Test
    fun whatThisAppCannotChangeIsKept() {
        editor("newer", draftOf(AUTOS.rules.last())) {
            assertEquals(1, count("This app is too old to change this one"))
            assertEquals(1, count("near for phase"))
            type("Name", "Still here")
            tap("Save this automation")
        }
        assertEquals<Any>(AutoOp.SetRule("H", AUTOS.rules.last().copy(name = "Still here")), lastWrite())
    }

    @Test
    fun tryingSaysWhatWouldHaveHappenedUntilTheRuleChanges() = editor("tried", draftOf(REVIEW)) { book ->
        tap("Show what this would have done lately")
        assertEquals<Any>(AutoOp.Try("H", REVIEW), sent.last().request)
        book.answered { copy(would = listOf(AutoWould("klaxon#228 decode OSPF traps", AUTO_NOW - 90, "Run llm-pr-review $KLAXON on claude-sandbox"))) }
        mainClock.advanceTimeBy(200)
        assertEquals(1, count("Run llm-pr-review $KLAXON"))
        tap("Ask me first")
        assertEquals(0, count("Run llm-pr-review $KLAXON"))
        tap("Show what this would have done lately")
        book.answered { copy(would = emptyList()) }
        mainClock.advanceTimeBy(200)
        assertEquals(1, count("Nothing lately would have started it."))
    }

    @Test
    fun deletingAsksOnceAndLeavesOnlyWhenItIsGone() {
        var left = 0
        editor("delete", draftOf(REVIEW), done = { left++ }) { book ->
            val before = left
            tap("Delete this automation")
            assertEquals(1, count("Delete Review it? Confirm or cancel."))
            tap("Delete", substring = false)
            assertEquals(before, left)
            book.answered { this }
            assertEquals(before + 1, left)
        }
        assertEquals<Any>(AutoOp.Drop("H", "R1"), lastWrite())
    }

    @Test
    fun aPullRequestIsWhereAReviewingRuleBegins() {
        val edited = mutableListOf<AutoRule>()
        thing("thing-starters", autos = AUTOS.copy(starters = AUTO_STARTERS), edited = edited) {
            assertEquals(0, count("Tell me when a command fails"), "one about something else")
            tap("Begin with: Have an agent review")
        }
        assertEquals(listOf(AutoTest("marked", "is", "yes"), AutoTest("repo", "is", "megaport/klaxon")), edited.single().`when`)
    }

    private fun thing(name: String, about: AutoAbout = ABOUT, key: String = KLAXON, autos: Autos = AUTOS, edited: MutableList<AutoRule> = mutableListOf(), act: SkikoComposeUiTest.() -> Unit) = each { frame, ground ->
        val book = told(autos).apply {
            look(key)
            answered { copy(about = about) }
        }
        edited.clear()
        shoot("autos-$name", frame, ground, act) {
            CompositionLocalProvider(LocalPageWide provides (frame == Frame.Desktop)) { AutoThingScreen(key, book, NAMES, NOW, AutoThingActions({}, { edited += it }, {}), PICKS) }
        }
    }

    @Test
    fun aPullRequestIsPromptedAboutNowOrLater() {
        val edited = mutableListOf<AutoRule>()
        thing("thing", edited = edited) {
            assertEquals(0, count("An agent needs you"), "a rule that is about something else")
            tap("When it has new commits, prompt an agent")
            tap("New rule about this")
            tap("New rule for just this pull request")
            tap("Edit Review it")
            assertEquals(0, count("Run Pull requests that need you now"), "it only notifies, which the hub will not do on demand")
            tap("Run Review it now")
            assertEquals<Any>(AutoOp.Now("H", REVIEW, KLAXON), lastWrite())
            tap("Prompt an open agent about this now")
            type("What to say", "Review {url}")
            tap("Send this prompt now")
        }
        val now = lastWrite() as AutoOp.Now
        assertEquals(KLAXON, now.key)
        assertEquals(null to listOf(AutoAct("prompt", pane = "S/n:4", text = "Review {url}")), now.rule.id to now.rule.`do`)
        assertEquals(listOf(listOf("pr.pushed"), listOf("pr.asked", "pr.replied", "pr.pushed"), listOf("pr.asked", "pr.replied", "pr.pushed"), listOf("pr.asked")), edited.map { it.on })
        assertEquals(listOf(true, false, true, false), edited.map { it.once })
    }

    @Test
    fun aMachineHasOneKindOfNewRuleAndNoPrompt() = thing("machine", AutoAbout("machine", "claude-sandbox", mapOf("machine" to JsonPrimitive("claude-sandbox"))), "S") {
        for (absent in listOf("Prompt an open agent", "new commits", "for just this")) assertEquals(0, count(absent), absent)
        assertEquals(1, count("Every time, for claude-sandbox"))
        assertEquals(1, count("None of them are about this."))
    }

    @Test
    fun theLastThingIsNeverShownAsThisOne() = each { frame, ground ->
        val book = told().apply {
            look("another")
            answered { copy(about = ABOUT) }
        }
        shoot("autos-asking", frame, ground, { assertEquals(0 to 1, count("megaport/klaxon#228") to count("Asking what is known about this")) }) {
            AutoThingScreen(KLAXON, book, NAMES, NOW, AutoThingActions({}, {}, {}), PICKS)
        }
    }

    @Test
    fun theWholeOfEachPageAtPhoneWidth() {
        val edited = draftOf(REVIEW.copy(start = "tap", once = true, until = AUTO_NOW + 86_400, `do` = REVIEW.`do` + AutoAct("prompt", pane = "S/n:4", text = "Look at {url} and say what changed since last time, in a few lines.")))
        val about = told().apply {
            look(KLAXON)
            answered { copy(about = ABOUT) }
        }
        fun page(name: String, height: Dp, content: @Composable () -> Unit) {
            val file = File("build/artboards/modals/autos-whole-$name.png")
            val _ = render(390.dp, height, themeOf("soft"), TypeScale.Phone, file) {
                CompositionLocalProvider(LocalConnectionStatus provides ConnectionStatus.Live("full"), content = content)
            }
            assertTrue(file.length() > 0)
        }
        page("list", 1500.dp) { AutosScreen(told(), NAMES, NOW, AutosActions({}, {}, {}, {}, {}, {})) }
        page("queue", 1500.dp) { AutosScreen(told(AUTOS.copy(queue = AUTO_QUEUE)), NAMES, NOW, AutosActions({}, {}, {}, {}, {}, {})) }
        page("starters", 1500.dp) { AutosScreen(told(BEGINNER), NAMES, NOW, AutosActions({}, {}, {}, {}, {}, {})) }
        page("beginning", 1700.dp) { RuleEditor(told(BEGINNER), newDraft(), NODES, NAMES, NOW, RuleEditorActions({}, {}, {}), PICKS) }
        page("starter", 2300.dp) { RuleEditor(told(BEGINNER), draftOf(AUTO_STARTERS[0].rule), NODES, NAMES, NOW, RuleEditorActions({}, {}, {}), PICKS) }
        page("editor", 2500.dp) { RuleEditor(told(), edited, NODES, NAMES, NOW, RuleEditorActions({}, {}, {}), PICKS) }
        page("thing", 1200.dp) { AutoThingScreen(KLAXON, about, NAMES, NOW, AutoThingActions({}, {}, {}), PICKS) }
    }
}
