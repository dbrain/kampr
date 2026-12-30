package dev.kampr.shared

import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoAction
import dev.kampr.shared.wire.AutoField
import dev.kampr.shared.wire.AutoLogged
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.AutoTrigger
import dev.kampr.shared.wire.AutoWaiting
import dev.kampr.shared.wire.Autos

internal const val AUTO_NOW = 1_798_597_119L
internal const val KLAXON = "https://github.com/megaport/klaxon/pull/228"

private val MACHINE = AutoField("machine", "Machine")
private val PR = listOf(MACHINE, AutoField("repo", "Repository"), AutoField("url", "Address"), AutoField("title", "Title"), AutoField("author", "Author"), AutoField("marked", "Marked in the list", listOf("yes", "no")))
private val AGENT = listOf(MACHINE, AutoField("agent", "Agent"), AutoField("cwd", "Folder"), AutoField("pane", "Session"), AutoField("tags", "Tags"))

internal val REVIEW = AutoRule(
    id = "R1",
    name = "Review it",
    on = listOf("pr.asked"),
    `when` = listOf(AutoTest("repo", "like", "megaport/*")),
    `do` = listOf(AutoAct("run", node = "S", args = listOf("llm-pr-review", "{url}"))),
)

internal val AUTOS = Autos(
    triggers = listOf(
        AutoTrigger("pr.asked", "pr", "You're asked for a review", PR),
        AutoTrigger("pr.replied", "pr", "Someone answered yours", PR + AutoField("how", "How", listOf("approved", "changes", "replied"))),
        AutoTrigger("pr.pushed", "pr", "New commits on one you reviewed", PR),
        AutoTrigger("agent.blocked", "agent", "An agent needs you", AGENT),
        AutoTrigger("agent.done", "agent", "An agent finished", AGENT),
        AutoTrigger("machine.offline", "machine", "A machine drops off", listOf(MACHINE)),
        AutoTrigger("run.finished", "run", "A command ends", listOf(MACHINE, AutoField("command", "Command"), AutoField("ok", "Worked", listOf("yes", "no")))),
        AutoTrigger("tide.turned", "tide", "The tide turned", listOf(AutoField("height", "Height"))),
    ),
    actions = listOf(AutoAction("notify", "Notify me"), AutoAction("run", "Run a command"), AutoAction("prompt", "Prompt an agent"), AutoAction("lights", "Turn the lights on")),
    fills = listOf("url", "repo", "author", "machine", "cwd", "pane"),
    rules = listOf(
        AutoRule(id = "blocked", name = "An agent needs you", on = listOf("agent.blocked"), `do` = listOf(AutoAct("notify")), builtin = true),
        AutoRule(id = "prs", name = "Pull requests that need you", on = listOf("pr.asked", "pr.replied"), `when` = listOf(AutoTest("marked", "is", "yes")), `do` = listOf(AutoAct("notify")), builtin = true, most = 20),
        REVIEW,
        AutoRule(id = "R2", name = "Look again", on = listOf("pr.pushed"), `when` = listOf(AutoTest("url", "is", KLAXON)), `do` = listOf(AutoAct("prompt", pane = "S/n:4", text = "{url} has new commits.")), start = "tap", once = true, until = AUTO_NOW + 3 * 86_400),
        AutoRule(id = "R3", name = "From a newer hub", on = listOf("moon.rose"), `when` = listOf(AutoTest("phase", "near", "full")), `do` = listOf(AutoAct("lights")), enabled = false),
    ),
    waiting = listOf(AutoWaiting("W1", "R2", "Look again", "klaxon#228 decode OSPF traps", AUTO_NOW - 300, "Prompt claude · klaxon", KLAXON, says = "sam pushed to it")),
    log = listOf(
        AutoLogged(AUTO_NOW - 400, "R1", "Review it", "klaxon#228 decode OSPF traps", "done", pane = "S/f:3", url = KLAXON),
        AutoLogged(AUTO_NOW - 90_000, "R1", "Review it", "klaxon#227 spelling", "failed", why = "claude-sandbox is offline", url = "https://github.com/megaport/klaxon/pull/227"),
        AutoLogged(AUTO_NOW - 90_100, "R1", "Review it", "klaxon#226", "unknown"),
        AutoLogged(AUTO_NOW - 90_200, "R1", "Review it", "klaxon#225", "exploded"),
    ),
)

internal val NAMES = AutoNames({ if (it == "S") "claude-sandbox" else it }, { if (it == "S/n:4") "claude · klaxon" else it })
